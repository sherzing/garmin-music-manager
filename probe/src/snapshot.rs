//! `snapshot` and `diff`: every audio file's path, size, dates and all readable object
//! properties (0xDC91 Use Count in particular) to a JSON file under `probe/out/`
//! (git-ignored: it holds the names of private audio). Check 8.

use crate::info::{prop_desc, supported_props};
use crate::look::is_system_folder;
use crate::props::{decode, is_play_state, prop_name, FALLBACK_PROPS};
use crate::watch::{open_ptp, out_dir, secs, Opts};
use anyhow::{Context, Result};
use mtp_rs::ptp::{
    ObjectHandle, ObjectInfo, ObjectPropertyCode, PtpError, PtpSession, ResponseCode, StorageId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

const AUDIO_EXT: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "adts", "wav", "m3u", "m3u8", "wma", "ogg", "flac", "opus",
];

#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub taken_at: String,
    pub label: Option<String>,
    pub model: String,
    pub firmware: String,
    pub virtual_watch: bool,
    pub props_source: String,
    pub files: Vec<FileRec>,
    /// Handles the watch lists in the audio folders but cannot describe. They are left out of
    /// `files`.
    #[serde(default)]
    pub nameless: Vec<u32>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct FileRec {
    pub path: String,
    pub handle: u32,
    pub size: u64,
    pub format: String,
    pub created: Option<String>,
    pub modified: Option<String>,
    /// Key: "0xdc91 UseCount". Value: decoded value, or {"error": ...}.
    pub props: BTreeMap<String, Value>,
}

fn is_audio(info: &ObjectInfo) -> bool {
    let ext = info
        .filename
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    AUDIO_EXT.contains(&ext.as_str())
        || mtp_rs::mtp::ObjectFormat(u16::from(info.format)).is_audio()
}

fn date(d: &Option<mtp_rs::ptp::DateTime>) -> Option<String> {
    d.as_ref().map(|d| {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}",
            d.year,
            d.month,
            d.day,
            d.hour,
            d.minute,
            d.second,
            d.offset.map(|o| format!(" {o:?}")).unwrap_or_default()
        )
    })
}

/// What is directly in `parent`. A handle the watch lists but cannot describe is left out and
/// noted in `nameless`: one such object must not end the whole walk.
pub(crate) async fn children(
    s: &PtpSession,
    sid: StorageId,
    parent: Option<ObjectHandle>,
    nameless: &mut Vec<u32>,
) -> Result<Vec<ObjectInfo>> {
    let handles = match parent {
        Some(p) => s.get_object_handles(sid, None, Some(p)).await?,
        // Root: 0xFFFFFFFF per the MTP spec, filtered by parent like mtp-rs does.
        None => {
            s.get_object_handles(sid, None, Some(ObjectHandle::ALL))
                .await?
        }
    };
    let mut out = Vec::new();
    for h in handles {
        let mut info = match s.get_object_info(h).await {
            Ok(info) => info,
            Err(PtpError::Protocol {
                code: ResponseCode::GeneralError,
                ..
            }) => {
                println!(
                    "  note: handle {:#x} is listed but cannot be described; left out",
                    h.0
                );
                nameless.push(h.0);
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        // The ObjectInfo dataset carries no handle: ptp::PtpSession::get_object_info leaves
        // `handle` at 0, so set it from the handle we asked about.
        info.handle = h;
        let keep = match parent {
            Some(p) => info.parent == p,
            None => info.parent.0 == 0 || info.parent.0 == 0xFFFF_FFFF || info.parent.0 == sid.0,
        };
        if keep {
            out.push(info);
        }
    }
    Ok(out)
}

fn not_supported(e: &PtpError) -> bool {
    matches!(e, PtpError::Protocol { code, .. }
        if *code == ResponseCode::OperationNotSupported || u16::from(*code) == 0xA80A)
}

pub async fn snapshot(opts: &Opts, label: Option<&str>, roots: &[String]) -> Result<PathBuf> {
    let (s, di) = open_ptp(opts).await?;
    let t0 = Instant::now();
    let sids = s.get_storage_ids().await?;

    // 1. Walk the audio folders.
    let mut files: Vec<(String, ObjectInfo)> = Vec::new();
    let mut nameless: Vec<u32> = Vec::new();
    for sid in sids {
        let root = children(&s, sid, None, &mut nameless)
            .await
            .context("listing the root")?;
        let mut todo: Vec<(ObjectHandle, String)> = root
            .iter()
            .filter(|o| o.is_folder() && !is_system_folder(&o.filename))
            .filter(|o| {
                roots.is_empty() || roots.iter().any(|r| r.eq_ignore_ascii_case(&o.filename))
            })
            .map(|o| (o.handle, o.filename.clone()))
            .collect();
        let mut seen: HashSet<ObjectHandle> = HashSet::new();
        files.extend(
            root.into_iter()
                .filter(|o| !o.is_folder() && is_audio(o))
                .map(|o| (o.filename.clone(), o)),
        );
        while let Some((h, p)) = todo.pop() {
            if !seen.insert(h) {
                continue; // never walk a folder twice, whatever the watch answers
            }
            for o in children(&s, sid, Some(h), &mut nameless).await? {
                let path = format!("{p}/{}", o.filename);
                if o.is_folder() {
                    todo.push((o.handle, path));
                } else if is_audio(&o) {
                    files.push((path, o));
                }
            }
        }
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    println!(
        "  [{:>10}] ok    walk: {} audio/playlist files",
        secs(t0.elapsed()),
        files.len()
    );

    // 2. Which properties to read, per format.
    let fallback_types: HashMap<u16, u16> = FALLBACK_PROPS.iter().copied().collect();
    let mut per_format: HashMap<u16, Vec<(u16, u16)>> = HashMap::new();
    let mut props_source = String::from("GetObjectPropsSupported + GetObjectPropDesc");
    let mut dead: HashSet<u16> = HashSet::new();
    let t1 = Instant::now();
    let mut out = Vec::new();
    for (i, (path, o)) in files.iter().enumerate() {
        let fmt = u16::from(o.format);
        if let std::collections::hash_map::Entry::Vacant(slot) = per_format.entry(fmt) {
            let list = match supported_props(&s, fmt).await {
                Ok(codes) => {
                    let mut v = Vec::new();
                    for c in codes {
                        let dt = match prop_desc(&s, c, fmt).await {
                            Some((_, dt, _)) => dt,
                            None => fallback_types.get(&c).copied().unwrap_or(0),
                        };
                        v.push((c, dt));
                    }
                    v
                }
                Err(e) => {
                    props_source =
                        format!("fallback list from the MTP spec (GetObjectPropsSupported: {e})");
                    FALLBACK_PROPS.to_vec()
                }
            };
            println!(
                "  format {fmt:#06x}: {} properties to read ({props_source})",
                list.len()
            );
            slot.insert(list);
        }
        let mut props = BTreeMap::new();
        for &(code, dt) in &per_format[&fmt] {
            if dead.contains(&code) {
                continue;
            }
            let key = format!("{code:#06x} {}", prop_name(code));
            match s
                .get_object_prop_value(o.handle, ObjectPropertyCode::from(code))
                .await
            {
                Ok(bytes) => {
                    props.insert(key, decode(dt, &bytes));
                }
                Err(e) if not_supported(&e) => {
                    dead.insert(code);
                }
                Err(e) => {
                    props.insert(key, serde_json::json!({ "error": e.to_string() }));
                }
            }
        }
        out.push(FileRec {
            path: path.clone(),
            handle: o.handle.0,
            size: o.size,
            format: format!("{fmt:#06x}"),
            created: date(&o.created),
            modified: date(&o.modified),
            props,
        });
        if (i + 1) % 50 == 0 {
            println!(
                "  ... {} / {} files ({})",
                i + 1,
                files.len(),
                secs(t1.elapsed())
            );
        }
    }
    println!(
        "  [{:>10}] ok    read properties of {} files",
        secs(t1.elapsed()),
        out.len()
    );
    if !dead.is_empty() {
        let mut d: Vec<String> = dead
            .iter()
            .map(|c| format!("{c:#06x} {}", prop_name(*c)))
            .collect();
        d.sort();
        println!("  not supported by the watch: {}", d.join(", "));
    }
    let _ = s.close().await;

    // 3. Summary of the play-state properties.
    for code in [0xDC91u16, 0xDC92, 0xDC93] {
        let key = format!("{code:#06x} {}", prop_name(code));
        let have: Vec<&Value> = out.iter().filter_map(|f| f.props.get(&key)).collect();
        let nonzero = have
            .iter()
            .filter(|v| {
                !matches!(v, Value::Number(n) if n.as_u64() == Some(0))
                    && !v.is_object()
                    && **v != ""
            })
            .count();
        println!(
            "  {key}: present on {} of {} files, non-zero/non-empty on {}",
            have.len(),
            out.len(),
            nonzero
        );
    }

    let snap = Snapshot {
        taken_at: chrono::Local::now().to_rfc3339(),
        label: label.map(str::to_string),
        model: di.model.clone(),
        firmware: di.device_version.clone(),
        virtual_watch: opts.virtual_dir.is_some(),
        props_source,
        files: out,
        nameless,
    };
    let dir = out_dir();
    std::fs::create_dir_all(&dir)?;
    let name = match label {
        Some(l) => format!(
            "snapshot-{}-{}.json",
            crate::names::stamp_now(),
            sanitize(l)
        ),
        None => format!("snapshot-{}.json", crate::names::stamp_now()),
    };
    let path = dir.join(name);
    std::fs::write(&path, serde_json::to_vec_pretty(&snap)?)?;
    println!();
    println!(
        "wrote {} (git-ignored; it lists your audio file names)",
        path.display()
    );
    Ok(path)
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

fn load(p: &Path) -> Result<Snapshot> {
    let bytes = std::fs::read(p).with_context(|| format!("reading {}", p.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("parsing {}", p.display()))
}

pub fn diff(a: &Path, b: &Path) -> Result<()> {
    let (a, b) = (load(a)?, load(b)?);
    println!(
        "before: {} files, taken {}{}",
        a.files.len(),
        a.taken_at,
        a.label
            .as_deref()
            .map(|l| format!(" ({l})"))
            .unwrap_or_default()
    );
    println!(
        "after:  {} files, taken {}{}",
        b.files.len(),
        b.taken_at,
        b.label
            .as_deref()
            .map(|l| format!(" ({l})"))
            .unwrap_or_default()
    );
    if a.firmware != b.firmware {
        println!("firmware changed: {} -> {}", a.firmware, b.firmware);
    }
    let am: BTreeMap<&str, &FileRec> = a.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let bm: BTreeMap<&str, &FileRec> = b.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let mut changes = 0;
    let mut play = 0;
    for (p, _) in am.iter().filter(|(p, _)| !bm.contains_key(*p)) {
        println!("REMOVED  {p}");
        changes += 1;
    }
    for (p, _) in bm.iter().filter(|(p, _)| !am.contains_key(*p)) {
        println!("ADDED    {p}");
        changes += 1;
    }
    for (p, fa) in &am {
        let Some(fb) = bm.get(p) else { continue };
        let mut lines = Vec::new();
        if fa.size != fb.size {
            lines.push(format!("size {} -> {}", fa.size, fb.size));
        }
        if fa.created != fb.created {
            lines.push(format!("created {:?} -> {:?}", fa.created, fb.created));
        }
        if fa.modified != fb.modified {
            lines.push(format!("modified {:?} -> {:?}", fa.modified, fb.modified));
        }
        if fa.handle != fb.handle {
            lines.push(format!("handle {:#x} -> {:#x}", fa.handle, fb.handle));
        }
        let keys: std::collections::BTreeSet<&String> =
            fa.props.keys().chain(fb.props.keys()).collect();
        for k in keys {
            let (va, vb) = (fa.props.get(k), fb.props.get(k));
            if va != vb {
                let code = u16::from_str_radix(k.get(2..6).unwrap_or("0"), 16).unwrap_or(0);
                let mark = if is_play_state(code) {
                    "  <== play state"
                } else {
                    ""
                };
                if is_play_state(code) {
                    play += 1;
                }
                lines.push(format!("{k}: {} -> {}{mark}", show(va), show(vb)));
            }
        }
        if !lines.is_empty() {
            changes += 1;
            println!("CHANGED  {p}");
            for l in lines {
                println!("         {l}");
            }
        }
    }
    println!();
    println!("{changes} file(s) differ; {play} play-state property change(s) (0xDC91 UseCount, 0xDC92 SkipCount, 0xDC93 LastAccessed)");
    Ok(())
}

fn show(v: Option<&Value>) -> String {
    v.map(|v| v.to_string())
        .unwrap_or_else(|| "(absent)".into())
}
