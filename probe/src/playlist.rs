//! `playlist-test`: in which form does the watch take a playlist?
//!
//! Writes three short real-audio tracks into a new folder `Music/gmm-probe-<stamp>-pl/` and
//! four playlists into `Music/`, each naming the three tracks in its own order, so a list seen
//! on the watch tells by name and order which form it was (see [`Form`]). Then it reads back
//! what the watch made of each. Everything runs on one raw PTP session, because the playlist
//! object (form D) needs `SetObjectReferences`, which mtp-rs's high-level API does not offer.

use crate::audio::{self, Kind, Tags};
use crate::names::{stamp_now, ProbeName};
use crate::snapshot::children;
use crate::transfer::refuse;
use crate::watch::{open_ptp, secs, timed, Opts};
use anyhow::{anyhow, Result};
use mtp_rs::ptp::{
    AssociationType, ObjectFormatCode, ObjectHandle, ObjectInfo, OperationCode, PtpError,
    PtpSession, ResponseCode, ResponseContainer, StorageId,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// The three test tracks: file name in the test folder, and the title in its tags.
pub const TRACKS: [(&str, &str); 3] = [
    ("one.mp3", "PL one"),
    ("two.mp3", "PL two"),
    ("three.mp3", "PL three"),
];

/// Object format M3U playlist.
pub const FORMAT_M3U_PLAYLIST: u16 = 0xBA11;
/// Object format abstract audio and video playlist.
pub const FORMAT_ABSTRACT_AV_PLAYLIST: u16 = 0xBA05;

/// Object format MP3.
pub const FORMAT_MP3: u16 = 0x3009;
/// Object format association (a folder).
pub const FORMAT_ASSOCIATION: u16 = 0x3001;

/// Seconds of audio per test track.
pub const TRACK_SECONDS: u64 = 5;

/// The four forms a playlist is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// `.m3u8`, UTF-8, LF, no header, full paths from the top of the watch. Order one, two, three.
    A,
    /// `.m3u8`, UTF-8, CRLF, no header, paths relative to `Music/`. Order three, two, one.
    B,
    /// `.m3u`, `#EXTM3U` and `#EXTINF`, LF, paths relative to the list's folder. Order two, one, three.
    C,
    /// A playlist object (format 0xBA05) with references. Order three, one, two.
    D,
}

/// The folder the tracks go into, directly in `Music/`.
pub fn folder_name(stamp: &str) -> ProbeName {
    ProbeName::folder(stamp, "pl")
}

/// The bytes of a list file (A to C); `None` for the playlist object D.
pub fn list_bytes(form: Form, stamp: &str, seconds: u64) -> Option<Vec<u8>> {
    let folder = folder_name(stamp);
    let mut out = String::new();
    match form {
        Form::A => {
            for &i in form.order() {
                out.push_str(&format!("Music/{folder}/{}\n", TRACKS[i].0));
            }
        }
        Form::B => {
            for &i in form.order() {
                out.push_str(&format!("{folder}/{}\r\n", TRACKS[i].0));
            }
        }
        Form::C => {
            out.push_str("#EXTM3U\n");
            for &i in form.order() {
                let (file, title) = TRACKS[i];
                out.push_str(&format!("#EXTINF:{seconds},gmm-probe - {title}\n"));
                out.push_str(&format!("{folder}/{file}\n"));
            }
        }
        Form::D => return None,
    }
    Some(out.into_bytes())
}

impl Form {
    /// The tracks (indexes into [`TRACKS`]) in this form's order.
    pub fn order(self) -> &'static [usize; 3] {
        match self {
            Form::A => &[0, 1, 2],
            Form::B => &[2, 1, 0],
            Form::C => &[1, 0, 2],
            Form::D => &[2, 0, 1],
        }
    }
}

/// The name a list is written under, directly in `Music/`.
pub fn list_name(form: Form, stamp: &str) -> ProbeName {
    let (tag, ext) = match form {
        Form::A => ("pl-A", "m3u8"),
        Form::B => ("pl-B", "m3u8"),
        Form::C => ("pl-C", "m3u"),
        Form::D => ("pl-D", "pla"),
    };
    ProbeName::new(stamp, tag, ext)
}

/// The object format a list is sent with.
pub fn list_format(form: Form) -> u16 {
    match form {
        Form::D => FORMAT_ABSTRACT_AV_PLAYLIST,
        _ => FORMAT_M3U_PLAYLIST,
    }
}

/// The references D sets, from the handles of the tracks one, two, three: three, one, two.
pub fn d_references(tracks: [u32; 3]) -> Vec<u32> {
    Form::D.order().iter().map(|&i| tracks[i]).collect()
}

/// An MTP array of UINT32: a UINT32 count, then the elements, little endian.
pub fn encode_u32_array(items: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + 4 * items.len());
    out.extend_from_slice(&(items.len() as u32).to_le_bytes());
    for item in items {
        out.extend_from_slice(&item.to_le_bytes());
    }
    out
}

/// Decode an MTP array of UINT32 (the data of a `GetObjectReferences` answer).
pub fn decode_u32_array(data: &[u8]) -> Result<Vec<u32>, String> {
    let u32_at = |i: usize| -> Option<u32> {
        Some(u32::from_le_bytes(data.get(i..i + 4)?.try_into().ok()?))
    };
    let count = u32_at(0).ok_or_else(|| format!("{} bytes, too short for a count", data.len()))?;
    let need = 4 + 4 * count as usize;
    if data.len() < need {
        return Err(format!(
            "count {count} needs {need} bytes, the answer has {}",
            data.len()
        ));
    }
    Ok((0..count as usize)
        .filter_map(|k| u32_at(4 + 4 * k))
        .collect())
}

/// Where the bytes read back first differ from the bytes sent; `None` when they are the same.
pub fn first_difference(sent: &[u8], got: &[u8]) -> Option<usize> {
    match sent.iter().zip(got).position(|(a, b)| a != b) {
        Some(i) => Some(i),
        None if sent.len() == got.len() => None,
        None => Some(sent.len().min(got.len())),
    }
}

/// The references the watch gives for a list, by track name, and whether they are in the order
/// D set or in the list's own order. `tracks` are the handles of one, two, three.
pub fn describe_references(refs: &[u32], tracks: [Option<u32>; 3], form: Form) -> String {
    if refs.is_empty() {
        return "0".to_string();
    }
    let names: Vec<String> = refs
        .iter()
        .map(|r| match tracks.iter().position(|t| *t == Some(*r)) {
            Some(i) => TRACKS[i].1.trim_start_matches("PL ").to_string(),
            None => format!("{r:#x}"),
        })
        .collect();
    let in_order = |f: Form| -> bool {
        let want: Vec<Option<u32>> = f.order().iter().map(|&i| tracks[i]).collect();
        let got: Vec<Option<u32>> = refs.iter().map(|r| Some(*r)).collect();
        want == got
    };
    let verdict = match (in_order(Form::D), in_order(form)) {
        (true, _) if form == Form::D => "the order D set",
        (true, _) => "the order D set, not this list's",
        (false, true) => "this list's own order",
        (false, false) => "neither order",
    };
    format!("{}: {} ({verdict})", refs.len(), names.join(", "))
}

/// `--only A,C` (any case, commas, spaces) to the forms; all four when empty.
pub fn parse_only(text: Option<&str>) -> Result<Vec<Form>, String> {
    let all = [Form::A, Form::B, Form::C, Form::D];
    let Some(text) = text else {
        return Ok(all.to_vec());
    };
    let mut picked = Vec::new();
    for part in text.split(',') {
        let form = match part.trim().to_ascii_uppercase().as_str() {
            "A" => Form::A,
            "B" => Form::B,
            "C" => Form::C,
            "D" => Form::D,
            other => return Err(format!("--only takes A, B, C or D, not {other:?}")),
        };
        picked.push(form);
    }
    Ok(all.into_iter().filter(|f| picked.contains(f)).collect())
}

/// The watch's answer to one step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Ok,
    /// A response code other than OK.
    Refused(u16),
    /// A transport or decoding error.
    Failed(String),
    /// No answer in time.
    Hung,
    /// Not tried, and why.
    Skipped(String),
}

/// One step of the run: what was sent and what the watch answered.
#[derive(Debug, Clone)]
pub struct StepRecord {
    pub what: String,
    pub answer: Answer,
}

/// What the read-back found for one list.
#[derive(Debug, Clone)]
pub struct Row {
    pub form: Form,
    pub listed: bool,
    pub format: Option<u16>,
    pub size: Option<u64>,
    /// `same`, `different at byte N ...`, `-` (D), or why it could not be read.
    pub bytes: String,
    /// See [`describe_references`]; or `refused 0x....` and the like.
    pub refs: String,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub steps: Vec<StepRecord>,
    pub rows: Vec<Row>,
}

#[cfg(test)]
impl Outcome {
    /// The answer to the first step whose description starts with `prefix`.
    pub fn answer(&self, prefix: &str) -> Option<&Answer> {
        self.steps
            .iter()
            .find(|s| s.what.starts_with(prefix))
            .map(|s| &s.answer)
    }
}

/// Make the three test tracks with ffmpeg in `dir`: artist `gmm-probe`, album
/// `gmm-probe <stamp> pl`, titles `PL one` to `PL three`, track numbers 1 to 3.
pub fn make_tracks(dir: &Path, stamp: &str) -> Result<[PathBuf; 3]> {
    let album = format!("gmm-probe {stamp} pl");
    let make = |i: usize| -> Result<PathBuf> {
        let (file, title) = TRACKS[i];
        audio::generate(
            dir,
            file,
            Kind::Mp3,
            TRACK_SECONDS,
            128,
            &Tags {
                title,
                album: &album,
                genre: None,
                track: Some(i as u32 + 1),
            },
        )
    };
    Ok([make(0)?, make(1)?, make(2)?])
}

/// How a failed call reads in the output.
fn answer_of(e: &PtpError) -> Answer {
    match e {
        PtpError::Protocol { code, .. } => Answer::Refused(u16::from(*code)),
        PtpError::Timeout => Answer::Hung,
        other => Answer::Failed(other.to_string()),
    }
}

impl std::fmt::Display for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Answer::Ok => write!(f, "ok"),
            Answer::Refused(code) => {
                write!(f, "refused {code:#06x} {:?}", ResponseCode::from(*code))
            }
            Answer::Failed(e) => write!(f, "failed: {e}"),
            Answer::Hung => write!(f, "no answer in time"),
            Answer::Skipped(why) => write!(f, "skipped: {why}"),
        }
    }
}

/// Run one call on the watch, print the answer, and record it. Never stops the run.
async fn attempt<T, F>(out: &mut Outcome, what: String, limit: Duration, fut: F) -> Option<T>
where
    F: std::future::Future<Output = std::result::Result<T, PtpError>>,
{
    let start = Instant::now();
    let (answer, value) = match tokio::time::timeout(limit, fut).await {
        Ok(Ok(v)) => (Answer::Ok, Some(v)),
        Ok(Err(e)) => (answer_of(&e), None),
        Err(_) => (Answer::Hung, None),
    };
    println!(
        "  [{:>10}] {what}\n               -> {answer}",
        secs(start.elapsed())
    );
    out.steps.push(StepRecord { what, answer });
    value
}

/// A raw `execute_*` result with the response code checked, like mtp-rs's own operations do.
fn checked<T>(
    operation: OperationCode,
    got: std::result::Result<(ResponseContainer, T), PtpError>,
) -> std::result::Result<T, PtpError> {
    let (resp, value) = got?;
    if resp.code == ResponseCode::Ok {
        Ok(value)
    } else {
        Err(PtpError::Protocol {
            code: resp.code,
            operation,
        })
    }
}

fn skip(out: &mut Outcome, what: String, why: &str) {
    let answer = Answer::Skipped(why.to_string());
    println!("  [{:>10}] {what}\n               -> {answer}", "-");
    out.steps.push(StepRecord { what, answer });
}

/// The ObjectInfo dataset for a new object.
fn new_object(name: &str, format: u16, size: u64) -> ObjectInfo {
    let mut info = ObjectInfo::default();
    info.format = ObjectFormatCode::from(format);
    info.size = size;
    info.filename = name.to_string();
    if format == FORMAT_ASSOCIATION {
        info.association_type = AssociationType::GenericFolder;
    }
    info
}

/// SendObjectInfo, then SendObject with `data` (unless `send_data` is false). Returns the new
/// handle when SendObjectInfo was accepted, and whether the data was accepted too.
#[allow(clippy::too_many_arguments)]
async fn send(
    s: &PtpSession,
    out: &mut Outcome,
    sid: StorageId,
    parent: ObjectHandle,
    path: &str,
    format: u16,
    data: &[u8],
    send_data: bool,
    limit: Duration,
) -> (Option<ObjectHandle>, bool) {
    let name = path.rsplit('/').next().unwrap_or(path);
    let info = new_object(name, format, data.len() as u64);
    let sent = attempt(
        out,
        format!(
            "SendObjectInfo {path}: storage {:#010x}, parent {:#x}, format {format:#06x}, size {}",
            sid.0,
            parent.0,
            data.len()
        ),
        limit,
        s.send_object_info(sid, parent, &info),
    )
    .await;
    let Some((_, _, handle)) = sent else {
        return (None, false);
    };
    println!("               new handle {:#x}", handle.0);
    if !send_data {
        return (Some(handle), true);
    }
    let accepted = attempt(
        out,
        format!("SendObject {path}: {} bytes", data.len()),
        limit + Duration::from_secs(data.len() as u64 / (256 * 1024)),
        s.send_object(data),
    )
    .await
    .is_some();
    (Some(handle), accepted)
}

/// GetObjectReferences for `handle`, decoded.
async fn references(
    s: &PtpSession,
    out: &mut Outcome,
    path: &str,
    handle: ObjectHandle,
    limit: Duration,
) -> Result<Vec<u32>, Answer> {
    let op = OperationCode::GetObjectReferences;
    let got = attempt(
        out,
        format!("GetObjectReferences {path} (handle {:#x})", handle.0),
        limit,
        async { checked(op, s.execute_with_receive(op, &[handle.0]).await) },
    )
    .await;
    let Some(data) = got else {
        return Err(out
            .steps
            .last()
            .map(|s| s.answer.clone())
            .unwrap_or(Answer::Hung));
    };
    decode_u32_array(&data).map_err(Answer::Failed)
}

/// Find a folder by name (any case) among `parent`'s children.
async fn folder_in(
    s: &PtpSession,
    sid: StorageId,
    parent: Option<ObjectHandle>,
    name: &str,
) -> Result<Option<ObjectInfo>> {
    let mut nameless = Vec::new();
    Ok(children(s, sid, parent, &mut nameless)
        .await?
        .into_iter()
        .find(|o| o.is_folder() && o.filename.eq_ignore_ascii_case(name)))
}

/// Everything after opening the session: write, then read back. Fails only before the first
/// write (no storage, no `Music/`, a name already taken); after that every step is reported
/// and the run goes on.
pub async fn run_on(
    s: &PtpSession,
    stamp: &str,
    forms: &[Form],
    tracks: &[PathBuf; 3],
    d_send_object: bool,
    timeout: Duration,
) -> Result<Outcome> {
    let limit = timeout * 2 + Duration::from_secs(30);
    let sid = *s
        .get_storage_ids()
        .await?
        .first()
        .ok_or_else(|| anyhow!("the watch shows no storage"))?;
    let music = folder_in(s, sid, None, "Music")
        .await?
        .ok_or_else(|| anyhow!("no Music/ folder on the watch (the probe makes none there)"))?;
    let folder = folder_name(stamp);
    let mut names = vec![folder.to_string()];
    names.extend(forms.iter().map(|f| list_name(*f, stamp).to_string()));
    let mut nameless = Vec::new();
    let in_music = children(s, sid, Some(music.handle), &mut nameless).await?;
    if let Some(taken) = in_music.iter().find(|o| names.contains(&o.filename)) {
        return Err(refuse(format!(
            "Music/{} already exists; the probe never sends to a used name",
            taken.filename
        )));
    }
    let track_bytes: Vec<Vec<u8>> = tracks
        .iter()
        .map(std::fs::read)
        .collect::<std::io::Result<_>>()?;

    let mut out = Outcome::default();
    // What may now be on the watch, for the closing summary.
    let mut on_watch: Vec<String> = Vec::new();
    let note = |on_watch: &mut Vec<String>, path: &str, h: Option<ObjectHandle>, data_ok: bool| {
        if let Some(h) = h {
            on_watch.push(format!(
                "{path} (handle {:#x}{})",
                h.0,
                if data_ok {
                    ""
                } else {
                    ", data refused: may be partial"
                }
            ));
        }
    };

    println!();
    println!("writing, stamp {stamp}:");
    let folder_path = format!("Music/{folder}");
    let (folder_handle, _) = send(
        s,
        &mut out,
        sid,
        music.handle,
        &folder_path,
        FORMAT_ASSOCIATION,
        &[],
        false,
        limit,
    )
    .await;
    note(
        &mut on_watch,
        &format!("{folder_path}/"),
        folder_handle,
        true,
    );

    let mut track_handles: [Option<u32>; 3] = [None; 3];
    for (i, (file, _)) in TRACKS.iter().enumerate() {
        let path = format!("{folder_path}/{file}");
        let Some(parent) = folder_handle else {
            skip(&mut out, format!("send {path}"), "the folder was not made");
            continue;
        };
        let (h, ok) = send(
            s,
            &mut out,
            sid,
            parent,
            &path,
            FORMAT_MP3,
            &track_bytes[i],
            true,
            limit,
        )
        .await;
        note(&mut on_watch, &path, h, ok);
        if ok {
            track_handles[i] = h.map(|h| h.0);
        }
    }

    // Handles from the sends, for the read-back when a list is not in the listing.
    let mut sent_handles: Vec<(Form, ObjectHandle)> = Vec::new();
    for &form in forms {
        let name = list_name(form, stamp);
        let path = format!("Music/{name}");
        let data = list_bytes(form, stamp, TRACK_SECONDS).unwrap_or_default();
        if form != Form::D {
            println!(
                "  list {form:?} content: {:?}",
                String::from_utf8_lossy(&data)
            );
        }
        let send_data = form != Form::D || d_send_object;
        let (h, ok) = send(
            s,
            &mut out,
            sid,
            music.handle,
            &path,
            list_format(form),
            &data,
            send_data,
            limit,
        )
        .await;
        note(&mut on_watch, &path, h, ok);
        let Some(h) = h else { continue };
        sent_handles.push((form, h));
        if form != Form::D {
            continue;
        }
        let what = "SetObjectReferences";
        let Some(handles) = track_handles.iter().copied().collect::<Option<Vec<u32>>>() else {
            skip(
                &mut out,
                format!("{what} {path}"),
                "not all three tracks are on the watch",
            );
            continue;
        };
        let refs = d_references([handles[0], handles[1], handles[2]]);
        let data = encode_u32_array(&refs);
        let op = OperationCode::SetObjectReferences;
        attempt(
            &mut out,
            format!(
                "{what} {path} (handle {:#x}): three, one, two = {:x?}; data {:02x?}",
                h.0, refs, data
            ),
            limit,
            async {
                let resp = s.execute_with_send(op, &[h.0], &data).await;
                checked(op, resp.map(|r| (r, ())))
            },
        )
        .await;
    }

    println!();
    println!("reading back:");
    let listed = match children(s, sid, Some(music.handle), &mut nameless).await {
        Ok(list) => list,
        Err(e) => {
            println!("  listing Music/ failed: {e:#}");
            Vec::new()
        }
    };
    if let Some(fh) = folder_handle {
        match children(s, sid, Some(fh), &mut nameless).await {
            Ok(list) => {
                let names: Vec<&str> = list.iter().map(|o| o.filename.as_str()).collect();
                println!("  {folder_path}/ lists {}: {names:?}", list.len());
            }
            Err(e) => println!("  listing {folder_path}/ failed: {e:#}"),
        }
    }
    for &form in forms {
        let name = list_name(form, stamp);
        let path = format!("Music/{name}");
        let found = listed.iter().find(|o| o.filename == name.as_str());
        let handle = found.map(|o| o.handle).or_else(|| {
            sent_handles
                .iter()
                .find(|(f, _)| *f == form)
                .map(|(_, h)| *h)
        });
        let mut row = Row {
            form,
            listed: found.is_some(),
            format: found.map(|o| u16::from(o.format)),
            size: found.map(|o| o.size),
            bytes: "-".to_string(),
            refs: "-".to_string(),
        };
        if let Some(sent) = list_bytes(form, stamp, TRACK_SECONDS) {
            row.bytes = match (found, handle) {
                (Some(_), Some(h)) => {
                    match attempt(
                        &mut out,
                        format!("GetObject {path}"),
                        limit,
                        s.get_object(h),
                    )
                    .await
                    {
                        Some(got) => match first_difference(&sent, &got) {
                            None => "same".to_string(),
                            Some(i) => format!(
                                "different at byte {i} (sent {:?}, got {:?}; {} vs {} bytes)",
                                sent.get(i).map(|b| *b as char),
                                got.get(i).map(|b| *b as char),
                                sent.len(),
                                got.len()
                            ),
                        },
                        None => format!("not read: {}", out.steps.last().unwrap().answer),
                    }
                }
                _ => "not listed".to_string(),
            };
        }
        if let Some(h) = handle {
            row.refs = match references(s, &mut out, &path, h, limit).await {
                Ok(refs) => describe_references(&refs, track_handles, form),
                Err(answer) => answer.to_string(),
            };
        }
        out.rows.push(row);
    }

    println!();
    println!("| list | in Music/ | format | size | bytes read back | references |");
    println!("|---|---|---|---|---|---|");
    for r in &out.rows {
        println!(
            "| {:?} {} | {} | {} | {} | {} | {} |",
            r.form,
            list_name(r.form, stamp),
            if r.listed { "yes" } else { "NO" },
            r.format.map_or("-".to_string(), |f| format!("{f:#06x}")),
            r.size.map_or("-".to_string(), |n| n.to_string()),
            r.bytes,
            r.refs
        );
    }
    let refused: Vec<&StepRecord> = out
        .steps
        .iter()
        .filter(|s| s.answer != Answer::Ok)
        .collect();
    println!();
    println!("steps not answered OK: {}", refused.len());
    for st in refused {
        println!("  {} -> {}", st.what, st.answer);
    }
    println!();
    println!("now on the watch (from the write answers):");
    if on_watch.is_empty() {
        println!("  nothing");
    }
    for line in &on_watch {
        println!("  {line}");
    }
    Ok(out)
}

/// `gmm-probe playlist-test`.
pub async fn run(opts: &Opts, only: Option<&str>, d_without_send_object: bool) -> Result<()> {
    let forms = parse_only(only).map_err(|e| anyhow!(e))?;
    let stamp = stamp_now();
    let tmp = tempfile::tempdir()?;
    let tracks = timed("generate three 5 s MP3s with ffmpeg", || {
        make_tracks(tmp.path(), &stamp)
    })?;
    let (s, _info) = open_ptp(opts).await?;
    let result = run_on(
        &s,
        &stamp,
        &forms,
        &tracks,
        !d_without_send_object,
        opts.timeout,
    )
    .await;
    let _ = s.close().await;
    result?;
    println!();
    println!("next: unplug the watch, let it index, then look at its playlist menu: which of");
    println!("      gmm-probe-{stamp}-pl-A/B/C/D shows, and in which order are PL one/two/three?");
    println!("      Plug in again, run `gmm-probe tree` to see what the watch kept or changed,");
    println!("      then remove it all with `gmm-probe delete-test --all-probe-files`.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAMP: &str = "20261213-220000";

    #[test]
    fn list_a_is_lf_full_paths_in_order_one_two_three() {
        let want = "Music/gmm-probe-20261213-220000-pl/one.mp3\n\
                    Music/gmm-probe-20261213-220000-pl/two.mp3\n\
                    Music/gmm-probe-20261213-220000-pl/three.mp3\n";
        assert_eq!(list_bytes(Form::A, STAMP, 5).unwrap(), want.as_bytes());
    }

    #[test]
    fn list_b_is_crlf_paths_from_music_in_order_three_two_one() {
        let want = "gmm-probe-20261213-220000-pl/three.mp3\r\n\
                    gmm-probe-20261213-220000-pl/two.mp3\r\n\
                    gmm-probe-20261213-220000-pl/one.mp3\r\n";
        assert_eq!(list_bytes(Form::B, STAMP, 5).unwrap(), want.as_bytes());
    }

    #[test]
    fn list_c_has_extm3u_and_extinf_lf_relative_paths_in_order_two_one_three() {
        let want = "#EXTM3U\n\
                    #EXTINF:7,gmm-probe - PL two\n\
                    gmm-probe-20261213-220000-pl/two.mp3\n\
                    #EXTINF:7,gmm-probe - PL one\n\
                    gmm-probe-20261213-220000-pl/one.mp3\n\
                    #EXTINF:7,gmm-probe - PL three\n\
                    gmm-probe-20261213-220000-pl/three.mp3\n";
        assert_eq!(list_bytes(Form::C, STAMP, 7).unwrap(), want.as_bytes());
    }

    #[test]
    fn no_list_starts_with_a_byte_order_mark_and_all_end_with_a_line_end() {
        for form in [Form::A, Form::B, Form::C] {
            let bytes = list_bytes(form, STAMP, 5).unwrap();
            assert!(!bytes.starts_with(&[0xEF, 0xBB, 0xBF]), "{form:?}");
            assert_eq!(bytes.last(), Some(&b'\n'), "{form:?}");
        }
    }

    #[test]
    fn d_has_no_file_content() {
        assert_eq!(list_bytes(Form::D, STAMP, 5), None);
    }

    #[test]
    fn each_form_has_its_name_and_object_format() {
        let got: Vec<(String, u16)> = [Form::A, Form::B, Form::C, Form::D]
            .into_iter()
            .map(|f| (list_name(f, STAMP).to_string(), list_format(f)))
            .collect();
        assert_eq!(
            got,
            [
                ("gmm-probe-20261213-220000-pl-A.m3u8".to_string(), 0xBA11),
                ("gmm-probe-20261213-220000-pl-B.m3u8".to_string(), 0xBA11),
                ("gmm-probe-20261213-220000-pl-C.m3u".to_string(), 0xBA11),
                ("gmm-probe-20261213-220000-pl-D.pla".to_string(), 0xBA05),
            ]
        );
    }

    #[test]
    fn the_folder_is_named_after_the_stamp() {
        assert_eq!(folder_name(STAMP).as_str(), "gmm-probe-20261213-220000-pl");
    }

    #[test]
    fn d_refers_to_three_one_two() {
        assert_eq!(d_references([0x11, 0x22, 0x33]), [0x33, 0x11, 0x22]);
    }

    #[test]
    fn a_u32_array_is_a_count_then_the_items_little_endian() {
        assert_eq!(
            encode_u32_array(&[0x0100_0076, 0x11, 0x22]),
            [3, 0, 0, 0, 0x76, 0, 0, 0x01, 0x11, 0, 0, 0, 0x22, 0, 0, 0]
        );
        assert_eq!(encode_u32_array(&[]), [0, 0, 0, 0]);
    }

    #[test]
    fn a_references_answer_decodes_to_its_handles() {
        let data = [2, 0, 0, 0, 0x76, 0, 0, 0x01, 0x11, 0, 0, 0];
        assert_eq!(decode_u32_array(&data), Ok(vec![0x0100_0076, 0x11]));
        assert_eq!(decode_u32_array(&[0, 0, 0, 0]), Ok(vec![]));
    }

    #[test]
    fn a_short_or_empty_references_answer_is_an_error() {
        assert!(decode_u32_array(&[]).is_err());
        assert!(decode_u32_array(&[2, 0, 0, 0, 1, 0, 0, 0]).is_err());
        assert!(decode_u32_array(&[1, 0]).is_err());
    }

    #[test]
    fn the_first_difference_is_found() {
        assert_eq!(first_difference(b"abc\n", b"abc\n"), None);
        assert_eq!(first_difference(b"abc\n", b"abc\r\n"), Some(3));
        assert_eq!(first_difference(b"abc\n", b"abc"), Some(3));
        assert_eq!(first_difference(b"", b"x"), Some(0));
    }

    #[test]
    fn references_are_named_and_checked_against_both_orders() {
        let tracks = [Some(0x11), Some(0x22), Some(0x33)];
        assert_eq!(
            describe_references(&[0x33, 0x11, 0x22], tracks, Form::D),
            "3: three, one, two (the order D set)"
        );
        assert_eq!(
            describe_references(&[0x33, 0x11, 0x22], tracks, Form::A),
            "3: three, one, two (the order D set, not this list's)"
        );
        assert_eq!(
            describe_references(&[0x11, 0x22, 0x33], tracks, Form::A),
            "3: one, two, three (this list's own order)"
        );
        assert_eq!(
            describe_references(&[0x22, 0x99], tracks, Form::B),
            "2: two, 0x99 (neither order)"
        );
        assert_eq!(describe_references(&[], tracks, Form::C), "0");
    }

    #[test]
    fn only_takes_a_comma_list_of_forms() {
        assert_eq!(parse_only(Some("A,c")), Ok(vec![Form::A, Form::C]));
        assert_eq!(parse_only(Some(" d , B ")), Ok(vec![Form::B, Form::D]));
        assert_eq!(
            parse_only(None),
            Ok(vec![Form::A, Form::B, Form::C, Form::D])
        );
        assert!(parse_only(Some("A,E")).is_err());
        assert!(parse_only(Some("")).is_err());
    }

    #[tokio::test]
    async fn the_whole_command_runs_on_the_virtual_watch_and_goes_on_past_refusals() {
        use crate::watch::{seed_virtual, virtual_config};
        use mtp_rs::transport::virtual_device::VirtualTransport;
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        seed_virtual(dir.path()).unwrap();
        let mut cfg = virtual_config(dir.path());
        cfg.serial = format!("playlist-test-{}", dir.path().display());
        cfg.watch_backing_dirs = false;
        cfg.send_object_answer_delay = Duration::ZERO;
        let transport: Arc<dyn mtp_rs::transport::Transport> = Arc::new(VirtualTransport::new(cfg));
        let s = PtpSession::open(transport, 1).await.unwrap();
        let audio = tempfile::tempdir().unwrap();
        let tracks = make_tracks(audio.path(), STAMP).unwrap();
        let all = [Form::A, Form::B, Form::C, Form::D];
        let timeout = Duration::from_secs(10);

        let out = run_on(&s, STAMP, &all, &tracks, true, timeout)
            .await
            .unwrap();

        let music = dir.path().join("Music");
        let folder = music.join("gmm-probe-20261213-220000-pl");
        for f in ["one.mp3", "two.mp3", "three.mp3"] {
            let bytes = std::fs::read(folder.join(f)).unwrap();
            assert!(bytes.starts_with(b"ID3"), "{f} is not the generated MP3");
        }
        for form in [Form::A, Form::B, Form::C] {
            let on_watch = std::fs::read(music.join(list_name(form, STAMP).as_str())).unwrap();
            assert_eq!(
                Some(on_watch),
                list_bytes(form, STAMP, TRACK_SECONDS),
                "{form:?}"
            );
        }
        let d = music.join("gmm-probe-20261213-220000-pl-D.pla");
        assert_eq!(std::fs::metadata(d).unwrap().len(), 0);
        // mtp-rs's virtual device has no references. It answers SetObjectReferences'
        // command with OperationNotSupported and then fails the data phase at the transport,
        // so the step is not OK (refused or failed); the run must go on to the read-back.
        let set = out
            .answer("SetObjectReferences")
            .expect("SetObjectReferences was tried");
        assert!(
            matches!(set, Answer::Refused(_) | Answer::Failed(_)),
            "{set:?}"
        );
        assert_eq!(out.rows.len(), 4);
        for row in &out.rows {
            assert!(row.listed, "{:?} not listed", row.form);
            assert!(
                row.refs.starts_with("refused 0x2005"),
                "{:?}: {}",
                row.form,
                row.refs
            );
            let want = if row.form == Form::D { "-" } else { "same" };
            assert_eq!(row.bytes, want, "{:?}", row.form);
        }

        // The same stamp again: refused before anything is written.
        let again = run_on(&s, STAMP, &all, &tracks, true, timeout).await;
        let err = again.unwrap_err();
        assert!(
            err.downcast_ref::<crate::transfer::GuardRefusal>()
                .is_some(),
            "{err}"
        );
        let _ = s.close().await;

        // delete-test --all-probe-files removes all of it.
        let opts = crate::watch::Opts {
            timeout,
            virtual_dir: Some(dir.path().into()),
            use_prop_list: true,
        };
        crate::writes::delete_test(&opts, &[], true).await.unwrap();
        let left: Vec<String> = std::fs::read_dir(&music)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("gmm-probe-"))
            .collect();
        assert_eq!(left, Vec::<String>::new());
    }
}
