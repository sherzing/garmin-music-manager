//! `playlist-test`: in which form does the watch take a playlist?
//!
//! Writes three short real-audio tracks into a new folder `Music/gmm-probe-<stamp>-pl/` and
//! four playlists into `Music/`, each naming the three tracks in its own order, so a list seen
//! on the watch tells by name and order which form it was (see [`Form`]). Then it reads back
//! what the watch made of each. Everything runs on one raw PTP session, because the playlist
//! object (form D) needs `SetObjectReferences`, which mtp-rs's high-level API does not offer.

use crate::audio::{self, Kind, Tags};
use crate::names::{is_stamp, stamp_now, ProbeName};
use crate::snapshot::children;
use crate::transfer::refuse;
use crate::watch::{open_ptp, secs, timed, Opts};
use anyhow::{anyhow, Result};
use mtp_rs::ptp::{
    AssociationType, ObjectFormatCode, ObjectHandle, ObjectInfo, OperationCode, PtpError,
    PtpSession, ResponseCode, ResponseContainer, StorageId,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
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

/// Round 2: the folder for the tracks with real-world names.
pub fn round2_folder(stamp: &str) -> ProbeName {
    ProbeName::folder(stamp, "pl2")
}

/// Round 2: the five track file names and titles.
pub fn round2_tracks() -> [(&'static str, &'static str); 5] {
    [
        ("01 With Space.mp3", "R2 one"),
        ("02 Rock & Roll (Live), Pt. 1.mp3", "R2 two"),
        ("03 It's #1.mp3", "R2 three"),
        ("04 Mot\u{f6}rhead \u{c7}a va.mp3", "R2 four"),
        (
            "05 A Very Long Track Name With Filler Words To See How The Watch Copes With Long File Names In Its Playlists Too, Ok.mp3",
            "R2 five",
        ),
    ]
}

/// Round 2: the entry in list N that names a file that is not on the watch.
pub const ROUND2_MISSING: &str = "99 Not There.mp3";

/// Round 2 list names: N (with a missing entry) and R (deleted and sent again).
pub fn round2_list_name(list: char, stamp: &str) -> ProbeName {
    ProbeName::new(stamp, &format!("pl2-{list}"), "m3u8")
}

/// List N, form A: tracks 1 to 5, with the missing entry between the second and third.
pub fn list_n_bytes(stamp: &str) -> Vec<u8> {
    let tracks = round2_tracks();
    let mut files: Vec<&str> = tracks.iter().map(|t| t.0).collect();
    files.insert(2, ROUND2_MISSING);
    form_a(stamp, &files)
}

/// Form A lines (`Music/<folder>/<file>`, LF) for files in the round-2 folder.
fn form_a(stamp: &str, files: &[&str]) -> Vec<u8> {
    let folder = round2_folder(stamp);
    files
        .iter()
        .map(|f| format!("Music/{folder}/{f}\n"))
        .collect::<String>()
        .into_bytes()
}

/// List R, form A: version 1 is tracks 1 then 2, version 2 (sent again) is 2 then 1.
pub fn list_r_bytes(stamp: &str, version: u8) -> Vec<u8> {
    let t = round2_tracks();
    match version {
        1 => form_a(stamp, &[t[0].0, t[1].0]),
        _ => form_a(stamp, &[t[1].0, t[0].0]),
    }
}

/// Round 3: the folder for its three tracks.
pub fn round3_folder(stamp: &str) -> ProbeName {
    ProbeName::folder(stamp, "pl3")
}

/// Round 3: the track file names and titles.
pub const ROUND3_TRACKS: [(&str, &str); 3] = [
    ("one.mp3", "R3 one"),
    ("two.mp3", "R3 two"),
    ("three.mp3", "R3 three"),
];

/// Round 3 list names: T (one track three times) and U (one track twice in a row).
pub fn round3_list_name(list: char, stamp: &str) -> ProbeName {
    ProbeName::new(stamp, &format!("pl3-{list}"), "m3u8")
}

/// Form A lines (`Music/<folder>/<file>`, LF) for files in the round-3 folder.
fn round3_form_a(stamp: &str, picks: &[usize]) -> Vec<u8> {
    let folder = round3_folder(stamp);
    picks
        .iter()
        .map(|&i| format!("Music/{folder}/{}\n", ROUND3_TRACKS[i].0))
        .collect::<String>()
        .into_bytes()
}

/// List T, form A: one, two, one, three, one.
pub fn list_t_bytes(stamp: &str) -> Vec<u8> {
    round3_form_a(stamp, &[0, 1, 0, 2, 0])
}

/// List U, form A: two, two.
pub fn list_u_bytes(stamp: &str) -> Vec<u8> {
    round3_form_a(stamp, &[1, 1])
}

/// What round 3 did and what the read-back found.
#[derive(Debug, Default)]
pub struct Round3 {
    pub steps: Outcome,
    pub look: Look,
}

/// Make round 3's three tracks with ffmpeg in `dir`.
pub fn make_round3_tracks(dir: &Path, stamp: &str) -> Result<[PathBuf; 3]> {
    let album = format!("gmm-probe {stamp} pl3");
    let make = |i: usize| -> Result<PathBuf> {
        audio::generate(
            dir,
            &format!("r3-{}.mp3", i + 1),
            Kind::Mp3,
            TRACK_SECONDS,
            128,
            &Tags {
                title: ROUND3_TRACKS[i].1,
                album: &album,
                genre: None,
                track: Some(i as u32 + 1),
            },
        )
    };
    Ok([make(0)?, make(1)?, make(2)?])
}

/// Round 3 after opening the session. Fails only before the first write.
pub async fn round3_on(
    s: &Arc<PtpSession>,
    stamp: &str,
    tracks: &[PathBuf; 3],
    timeout: Duration,
    pause: Duration,
) -> Result<Round3> {
    check_look_stamp(stamp)?;
    let limit = timeout * 2 + Duration::from_secs(30);
    let (sid, music) = storage_and_music(s).await?;
    let folder = round3_folder(stamp);
    let t_name = round3_list_name('T', stamp);
    let u_name = round3_list_name('U', stamp);
    let names = [folder.as_str(), t_name.as_str(), u_name.as_str()];
    let mut nameless = Vec::new();
    let in_music = children(s, sid, Some(music.handle), &mut nameless).await?;
    if let Some(taken) = in_music
        .iter()
        .find(|o| names.contains(&o.filename.as_str()))
    {
        return Err(refuse(format!(
            "Music/{} already exists; the probe never sends to a used name",
            taken.filename
        )));
    }
    let track_bytes: Vec<Vec<u8>> = tracks
        .iter()
        .map(std::fs::read)
        .collect::<std::io::Result<_>>()?;
    let mut r3 = Round3::default();
    let out = &mut r3.steps;

    println!();
    println!("round 3, writing, stamp {stamp}:");
    let folder_path = format!("Music/{folder}");
    let (folder_handle, _) = send(
        s,
        out,
        sid,
        music.handle,
        &folder_path,
        FORMAT_ASSOCIATION,
        &[],
        false,
        limit,
    )
    .await;
    for (i, (file, _)) in ROUND3_TRACKS.iter().enumerate() {
        let path = format!("{folder_path}/{file}");
        let Some(parent) = folder_handle else {
            skip(out, format!("send {path}"), "the folder was not made");
            continue;
        };
        send(
            s,
            out,
            sid,
            parent,
            &path,
            FORMAT_MP3,
            &track_bytes[i],
            true,
            limit,
        )
        .await;
    }
    let t = list_t_bytes(stamp);
    let u = list_u_bytes(stamp);
    for (label, name, bytes) in [("T", &t_name, &t), ("U", &u_name, &u)] {
        println!("  list {label} content: {}", escaped_lines(bytes).concat());
        let path = format!("Music/{name}");
        send(
            s,
            out,
            sid,
            music.handle,
            &path,
            FORMAT_M3U_PLAYLIST,
            bytes,
            true,
            limit,
        )
        .await;
    }

    println!();
    println!("round 3, reading back:");
    let mut nameless = Vec::new();
    let in_music = children(s, sid, Some(music.handle), &mut nameless)
        .await
        .unwrap_or_else(|e| {
            println!("  listing Music/ failed: {e:#}");
            Vec::new()
        });
    if let Some(f) = look_folder(s, sid, &in_music, folder.as_str())
        .await
        .unwrap_or_else(|e| {
            println!("  listing {folder}/ failed: {e:#}");
            None
        })
    {
        r3.look.folders.push(f);
    }
    for (label, name, sent) in [("T", &t_name, &t), ("U", &u_name, &u)] {
        let found = look_list(
            s,
            &in_music,
            label,
            name.as_str(),
            Some(sent),
            &r3.look.folders,
            limit,
            pause,
        )
        .await;
        r3.look.lists.extend(found);
    }
    let refused: Vec<&StepRecord> = r3
        .steps
        .steps
        .iter()
        .filter(|s| s.answer != Answer::Ok)
        .collect();
    println!();
    println!("steps not answered OK: {}", refused.len());
    for st in refused {
        println!("  {} -> {}", st.what, st.answer);
    }
    Ok(r3)
}

/// `gmm-probe playlist-test --round3`.
pub async fn round3(opts: &Opts) -> Result<()> {
    let stamp = stamp_now();
    let tmp = tempfile::tempdir()?;
    let tracks = timed("generate three 5 s MP3s with ffmpeg", || {
        make_round3_tracks(tmp.path(), &stamp)
    })?;
    let (s, _info) = open_ptp(opts).await?;
    let s = Arc::new(s);
    let result = round3_on(&s, &stamp, &tracks, opts.timeout, READ_PAUSE).await;
    if let Ok(s) = Arc::try_unwrap(s) {
        let _ = s.close().await;
    }
    let r3 = result?;
    print_summary(&stamp, &r3.look);
    println!();
    println!("next: unplug, let the watch index, look at the playlist menu for");
    println!("      gmm-probe-{stamp}-pl3-T (one, two, one, three, one) and -U (two, two):");
    println!("      are the repeats there? Plug in again, then");
    println!("      `gmm-probe playlist-test --look {stamp}`, and finally");
    println!("      `gmm-probe delete-test --stamp {stamp}`.");
    Ok(())
}

/// One read of a list: what GetObjectInfo said, and the bytes (or how far the read got and why
/// it stopped).
#[derive(Debug, Clone)]
pub struct TryRead {
    pub info: String,
    pub result: std::result::Result<Vec<u8>, (usize, String)>,
}

/// The reads of one list until two in a row gave the same bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settled {
    /// One line per try.
    pub lines: Vec<String>,
    /// The bytes of the last complete read.
    pub bytes: Option<Vec<u8>>,
    /// Whether two complete reads in a row gave the same bytes.
    pub settled: bool,
}

/// Read up to `tries` times, `pause` apart, until two reads in a row give the same bytes.
pub async fn read_until_settled<F, Fut>(mut read: F, tries: usize, pause: Duration) -> Settled
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = TryRead>,
{
    let mut out = Settled {
        lines: Vec::new(),
        bytes: None,
        settled: false,
    };
    // Whether the try before this one was complete (its bytes are then in `out.bytes`).
    let mut before_complete = false;
    for i in 1..=tries {
        if i > 1 && !pause.is_zero() {
            tokio::time::sleep(pause).await;
        }
        let t = read().await;
        match t.result {
            Err((n, e)) => {
                out.lines
                    .push(format!("try {i}: stopped after {n} B: {e}; {}", t.info));
                before_complete = false;
            }
            Ok(bytes) => {
                let verdict = match (&out.bytes, before_complete) {
                    (None, _) => "first complete read",
                    (Some(prev), true) if *prev == bytes => "same as the try before",
                    (Some(_), true) => "different from the try before",
                    (Some(prev), false) if *prev == bytes => {
                        "same as the last complete read, but not the try before"
                    }
                    (Some(_), false) => "different from the last complete read",
                };
                out.lines
                    .push(format!("try {i}: {} B, {verdict}; {}", bytes.len(), t.info));
                out.settled = verdict == "same as the try before";
                out.bytes = Some(bytes);
                before_complete = true;
                if out.settled {
                    break;
                }
            }
        }
    }
    out
}

/// Bytes as text with every line end, control byte and non-ASCII byte made visible
/// (`\n`, `\r`, `\t`, `\\`, `\xNN`), one string per line (split after each LF).
pub fn escaped_lines(bytes: &[u8]) -> Vec<String> {
    bytes
        .split_inclusive(|b| *b == b'\n')
        .map(|line| {
            let mut out = String::new();
            for &b in line {
                match b {
                    b'\n' => out.push_str("\\n"),
                    b'\r' => out.push_str("\\r"),
                    b'\t' => out.push_str("\\t"),
                    b'\\' => out.push_str("\\\\"),
                    0x20..=0x7e => out.push(b as char),
                    _ => out.push_str(&format!("\\x{b:02x}")),
                }
            }
            out
        })
        .collect()
}

/// `same`, or where the bytes read back differ and what they are.
pub fn describe_difference(sent: &[u8], got: &[u8]) -> String {
    match first_difference(sent, got) {
        None => "same".to_string(),
        Some(i) => format!(
            "different at byte {i} ({} bytes sent, {} read back); read back: {}",
            sent.len(),
            got.len(),
            escaped_lines(got).concat()
        ),
    }
}

/// Duplicates in a folder listing: a handle listed more than once, or a name on more than
/// one handle. Empty when there are none.
pub fn duplicates(entries: &[(u32, &str)]) -> Vec<String> {
    let mut found = Vec::new();
    let mut seen_handles: Vec<u32> = Vec::new();
    let mut seen_names: Vec<&str> = Vec::new();
    for &(handle, name) in entries {
        if !seen_handles.contains(&handle) {
            seen_handles.push(handle);
            let n = entries.iter().filter(|(h, _)| *h == handle).count();
            if n > 1 {
                found.push(format!("handle {handle:#x} listed {n} times"));
            }
        }
        if !seen_names.contains(&name) {
            seen_names.push(name);
            let mut handles: Vec<u32> = entries
                .iter()
                .filter(|(_, n)| *n == name)
                .map(|(h, _)| *h)
                .collect();
            handles.dedup();
            handles.sort_unstable();
            handles.dedup();
            if handles.len() > 1 {
                let list: Vec<String> = handles.iter().map(|h| format!("{h:#x}")).collect();
                found.push(format!(
                    "name {name:?} on {} handles: {}",
                    handles.len(),
                    list.join(", ")
                ));
            }
        }
    }
    found
}

/// `--look` takes a stamp as the write run printed it; anything else is refused.
pub fn check_look_stamp(stamp: &str) -> Result<()> {
    if is_stamp(stamp) {
        Ok(())
    } else {
        Err(refuse(format!(
            "{stamp:?} is not a stamp like 20261213-220000 (as playlist-test printed it)"
        )))
    }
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
                let entries: Vec<(u32, &str)> = list
                    .iter()
                    .map(|o| (o.handle.0, o.filename.as_str()))
                    .collect();
                println!("  {folder_path}/ lists {}:", list.len());
                for o in &list {
                    println!(
                        "    handle {:#x}  {}  format {:#06x}  {} B",
                        o.handle.0,
                        o.filename,
                        u16::from(o.format),
                        o.size
                    );
                }
                for d in duplicates(&entries) {
                    println!("    DUPLICATE: {d}");
                }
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
                        Some(got) => describe_difference(&sent, &got),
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

/// One entry of a probe track folder as the watch lists it.
#[derive(Debug, Clone)]
pub struct LookEntry {
    pub handle: u32,
    pub name: String,
}

/// A probe track folder and what the watch lists in it.
#[derive(Debug, Clone)]
pub struct LookFolder {
    pub name: String,
    pub entries: Vec<LookEntry>,
}

/// One list as the watch has it now.
#[derive(Debug, Clone)]
pub struct LookList {
    /// `A` to `D` (first run), `N` or `R` (round 2).
    pub label: String,
    /// The size GetObjectInfo reports before the reads.
    pub size: u64,
    /// The bytes of the last complete read.
    pub bytes: Option<Vec<u8>>,
    /// Whether two reads in a row gave the same bytes.
    pub settled: bool,
    /// GetObjectReferences: (handle, name) per reference in order, or why there are none.
    pub refs: std::result::Result<Vec<(u32, String)>, String>,
}

#[derive(Debug, Default)]
pub struct Look {
    pub folders: Vec<LookFolder>,
    pub lists: Vec<LookList>,
}

/// How often a list is read until two reads agree, and the pause between reads.
pub const READ_TRIES: usize = 5;
pub const READ_PAUSE: Duration = Duration::from_secs(2);

fn ptp_date(d: &Option<mtp_rs::ptp::DateTime>) -> String {
    match d {
        None => "-".to_string(),
        Some(d) => format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}{}",
            d.year,
            d.month,
            d.day,
            d.hour,
            d.minute,
            d.second,
            d.offset.map(|o| format!(" {o:?}")).unwrap_or_default()
        ),
    }
}

fn print_bytes(bytes: &[u8]) {
    if bytes.is_empty() {
        println!("      (no bytes)");
    }
    for line in escaped_lines(bytes) {
        println!("      | {line}");
    }
}

/// GetObject through mtp-rs's stream, keeping what arrived when the watch stops early.
/// mtp-rs stops when the watch sends less than the length in its own data-container header.
async fn read_object(
    s: &Arc<PtpSession>,
    handle: ObjectHandle,
    limit: Duration,
) -> std::result::Result<Vec<u8>, (usize, String)> {
    let mut bytes = Vec::new();
    let mut stream = match tokio::time::timeout(limit, s.get_object_stream(handle)).await {
        Ok(Ok(st)) => st,
        Ok(Err(e)) => return Err((0, format!("GetObject not started: {e}"))),
        Err(_) => return Err((0, "GetObject: no answer in time".to_string())),
    };
    loop {
        match tokio::time::timeout(limit, stream.next_chunk()).await {
            Ok(None) => return Ok(bytes),
            Ok(Some(Ok(chunk))) => bytes.extend_from_slice(&chunk),
            Ok(Some(Err(e))) => {
                let _ = stream.cancel(Duration::from_millis(300)).await;
                return Err((bytes.len(), e.to_string()));
            }
            Err(_) => {
                let _ = stream.cancel(Duration::from_millis(300)).await;
                return Err((bytes.len(), "no more data in time".to_string()));
            }
        }
    }
}

/// GetObjectInfo for a list's handle, refusing it unless the watch still gives it `name`.
async fn list_info(s: &PtpSession, handle: ObjectHandle, name: &str) -> Result<ObjectInfo> {
    let info = s.get_object_info(handle).await?;
    if info.filename != name {
        return Err(refuse(format!(
            "handle {:#x} is now {:?}, not {name:?}; not read",
            handle.0, info.filename
        )));
    }
    Ok(info)
}

/// List one probe track folder: raw GetObjectHandles, then handle, name, format, size and
/// parent per entry, and any duplicates. `None` when `folder` is not in `in_music`.
async fn look_folder(
    s: &PtpSession,
    sid: StorageId,
    in_music: &[ObjectInfo],
    folder: &str,
) -> Result<Option<LookFolder>> {
    let found: Vec<&ObjectInfo> = in_music
        .iter()
        .filter(|o| o.is_folder() && o.filename == folder)
        .collect();
    if found.is_empty() {
        println!("Music/{folder}/: not there");
        return Ok(None);
    }
    if found.len() > 1 {
        println!("Music/{folder}/: {} folders with this name!", found.len());
    }
    let mut entries = Vec::new();
    for f in found {
        let handles = s.get_object_handles(sid, None, Some(f.handle)).await?;
        let raw: Vec<String> = handles.iter().map(|h| format!("{:#x}", h.0)).collect();
        println!(
            "Music/{folder}/ (handle {:#x}): GetObjectHandles gives {}: [{}]",
            f.handle.0,
            handles.len(),
            raw.join(", ")
        );
        for h in handles {
            match s.get_object_info(h).await {
                Ok(o) => {
                    println!(
                        "    handle {:#x}  {}  format {:#06x}  {} B  parent {:#x}{}",
                        h.0,
                        o.filename,
                        u16::from(o.format),
                        o.size,
                        o.parent.0,
                        if o.parent == f.handle {
                            ""
                        } else {
                            "  (NOT this folder)"
                        }
                    );
                    entries.push(LookEntry {
                        handle: h.0,
                        name: o.filename,
                    });
                }
                Err(e) => println!("    handle {:#x}  cannot be described: {e}", h.0),
            }
        }
    }
    let pairs: Vec<(u32, &str)> = entries
        .iter()
        .map(|e| (e.handle, e.name.as_str()))
        .collect();
    let dups = duplicates(&pairs);
    if dups.is_empty() {
        println!("    no duplicates (each handle once, each name on one handle)");
    }
    for d in dups {
        println!("    DUPLICATE: {d}");
    }
    Ok(Some(LookFolder {
        name: folder.to_string(),
        entries,
    }))
}

/// Look at one list: GetObjectInfo, reads until two agree (each try on one line), the final
/// bytes escaped and against `sent`, and GetObjectReferences named by file. Reads only
/// objects named exactly `name` (a probe name).
#[allow(clippy::too_many_arguments)]
async fn look_list(
    s: &Arc<PtpSession>,
    in_music: &[ObjectInfo],
    label: &str,
    name: &str,
    sent: Option<&[u8]>,
    folders: &[LookFolder],
    limit: Duration,
    pause: Duration,
) -> Vec<LookList> {
    assert!(
        crate::names::is_probe_name(name),
        "look reads only probe names"
    );
    let hits: Vec<ObjectHandle> = in_music
        .iter()
        .filter(|o| o.filename == name)
        .map(|o| o.handle)
        .collect();
    println!();
    if hits.is_empty() {
        println!("{label} Music/{name}: not there");
    }
    let mut out = Vec::new();
    for h in hits {
        let info = match list_info(s, h, name).await {
            Ok(i) => i,
            Err(e) => {
                println!("{label} Music/{name}: {e:#}");
                continue;
            }
        };
        println!(
            "{label} Music/{name}: handle {:#x}, format {:#06x}, size {} B, modified {}",
            h.0,
            u16::from(info.format),
            info.size,
            ptp_date(&info.modified)
        );
        let read = || {
            let s = Arc::clone(s);
            let name = name.to_string();
            async move {
                let info = match list_info(&s, h, &name).await {
                    Ok(i) => format!(
                        "GetObjectInfo {} B, modified {}",
                        i.size,
                        ptp_date(&i.modified)
                    ),
                    Err(e) => {
                        return TryRead {
                            info: "-".to_string(),
                            result: Err((0, format!("GetObjectInfo: {e:#}"))),
                        }
                    }
                };
                TryRead {
                    info,
                    result: read_object(&s, h, limit).await,
                }
            }
        };
        let settled = read_until_settled(read, READ_TRIES, pause).await;
        for line in &settled.lines {
            println!("  {line}");
        }
        match &settled.bytes {
            Some(b) => {
                println!(
                    "  final bytes ({} B, {}):",
                    b.len(),
                    if settled.settled {
                        "two reads in a row agree"
                    } else {
                        "NOT settled"
                    }
                );
                print_bytes(b);
                if let Some(sent) = sent {
                    println!(
                        "  against what the probe sent: {}",
                        describe_difference(sent, b)
                    );
                }
            }
            None => println!("  no complete read in {READ_TRIES} tries"),
        }
        let op = OperationCode::GetObjectReferences;
        let refs = match checked(op, s.execute_with_receive(op, &[h.0]).await) {
            Err(e) => Err(answer_of(&e).to_string()),
            Ok(data) => match decode_u32_array(&data) {
                Err(e) => Err(format!("cannot decode: {e}")),
                Ok(handles) => {
                    let mut named = Vec::new();
                    for r in handles {
                        let known = folders.iter().find_map(|f| {
                            f.entries
                                .iter()
                                .find(|e| e.handle == r)
                                .map(|e| format!("{}/{}", f.name, e.name))
                        });
                        let label = match known {
                            Some(l) => l,
                            None => match s.get_object_info(ObjectHandle(r)).await {
                                Ok(o) => {
                                    format!("{} (elsewhere: parent {:#x})", o.filename, o.parent.0)
                                }
                                Err(e) => format!("(cannot be described: {e})"),
                            },
                        };
                        named.push((r, label));
                    }
                    Ok(named)
                }
            },
        };
        match &refs {
            Ok(named) => {
                println!("  GetObjectReferences: {}", named.len());
                for (i, (r, l)) in named.iter().enumerate() {
                    println!("    {}. handle {r:#x}  {l}", i + 1);
                }
            }
            Err(e) => println!("  GetObjectReferences: {e}"),
        }
        out.push(LookList {
            label: label.to_string(),
            size: info.size,
            bytes: settled.bytes,
            settled: settled.settled,
            refs,
        });
    }
    out
}

/// The lists of the first run (`-pl`), round 2 (`-pl2`) and round 3 (`-pl3`): label, name,
/// bytes sent.
fn lists_of(stamp: &str) -> Vec<(String, ProbeName, Option<Vec<u8>>)> {
    let mut lists: Vec<(String, ProbeName, Option<Vec<u8>>)> = [Form::A, Form::B, Form::C, Form::D]
        .into_iter()
        .map(|f| {
            (
                format!("{f:?}"),
                list_name(f, stamp),
                Some(list_bytes(f, stamp, TRACK_SECONDS).unwrap_or_default()),
            )
        })
        .collect();
    lists.push((
        "N".into(),
        round2_list_name('N', stamp),
        Some(list_n_bytes(stamp)),
    ));
    lists.push((
        "R".into(),
        round2_list_name('R', stamp),
        Some(list_r_bytes(stamp, 2)),
    ));
    lists.push((
        "T".into(),
        round3_list_name('T', stamp),
        Some(list_t_bytes(stamp)),
    ));
    lists.push((
        "U".into(),
        round3_list_name('U', stamp),
        Some(list_u_bytes(stamp)),
    ));
    lists
}

async fn storage_and_music(s: &PtpSession) -> Result<(StorageId, ObjectInfo)> {
    let sid = *s
        .get_storage_ids()
        .await?
        .first()
        .ok_or_else(|| anyhow!("the watch shows no storage"))?;
    let music = folder_in(s, sid, None, "Music")
        .await?
        .ok_or_else(|| anyhow!("no Music/ folder on the watch"))?;
    Ok((sid, music))
}

/// `--look`: read what is on the watch for `stamp` (first run, round 2, round 3), write nothing.
/// Only objects named with this stamp's probe names are read (GetObject); other objects are
/// only named.
pub async fn look_on(
    s: &Arc<PtpSession>,
    stamp: &str,
    timeout: Duration,
    pause: Duration,
) -> Result<Look> {
    check_look_stamp(stamp)?;
    let limit = timeout * 2 + Duration::from_secs(30);
    let (sid, music) = storage_and_music(s).await?;
    let mut nameless = Vec::new();
    let in_music = children(s, sid, Some(music.handle), &mut nameless).await?;
    let mut look = Look::default();
    println!();
    for folder in [
        folder_name(stamp),
        round2_folder(stamp),
        round3_folder(stamp),
    ] {
        if let Some(f) = look_folder(s, sid, &in_music, folder.as_str()).await? {
            look.folders.push(f);
        }
    }
    for (label, name, sent) in lists_of(stamp) {
        let found = look_list(
            s,
            &in_music,
            &label,
            name.as_str(),
            sent.as_deref(),
            &look.folders,
            limit,
            pause,
        )
        .await;
        look.lists.extend(found);
    }
    Ok(look)
}

fn print_summary(stamp: &str, look: &Look) {
    println!();
    println!("summary for {stamp}:");
    for f in &look.folders {
        let pairs: Vec<(u32, &str)> = f
            .entries
            .iter()
            .map(|e| (e.handle, e.name.as_str()))
            .collect();
        let dups = duplicates(&pairs);
        println!(
            "  {}/: {} entries, {}",
            f.name,
            f.entries.len(),
            if dups.is_empty() {
                "no duplicates".to_string()
            } else {
                dups.join("; ")
            }
        );
    }
    for l in &look.lists {
        println!(
            "  {}: {} B per GetObjectInfo, {}, references {}",
            l.label,
            l.size,
            match (&l.bytes, l.settled) {
                (Some(b), true) => format!("read {} B, settled", b.len()),
                (Some(b), false) => format!("read {} B, NOT settled", b.len()),
                (None, _) => "NOT read whole".to_string(),
            },
            match &l.refs {
                Ok(r) => r.len().to_string(),
                Err(e) => e.clone(),
            }
        );
    }
}

/// `gmm-probe playlist-test --look <stamp>`.
pub async fn look(opts: &Opts, stamp: &str) -> Result<()> {
    check_look_stamp(stamp)?;
    let (s, _info) = open_ptp(opts).await?;
    let s = Arc::new(s);
    let result = look_on(&s, stamp, opts.timeout, READ_PAUSE).await;
    if let Ok(s) = Arc::try_unwrap(s) {
        let _ = s.close().await;
    }
    let look = result?;
    print_summary(stamp, &look);
    println!();
    println!(
        "nothing was written. Remove this run's files with `gmm-probe delete-test --stamp {stamp}`."
    );
    Ok(())
}

/// Make round 2's five tracks with ffmpeg in `dir`. The local files have plain names; the
/// real names are given only on the watch.
pub fn make_round2_tracks(dir: &Path, stamp: &str) -> Result<[PathBuf; 5]> {
    let album = format!("gmm-probe {stamp} pl2");
    let tracks = round2_tracks();
    let make = |i: usize| -> Result<PathBuf> {
        audio::generate(
            dir,
            &format!("r2-{}.mp3", i + 1),
            Kind::Mp3,
            TRACK_SECONDS,
            128,
            &Tags {
                title: tracks[i].1,
                album: &album,
                genre: None,
                track: Some(i as u32 + 1),
            },
        )
    };
    Ok([make(0)?, make(1)?, make(2)?, make(3)?, make(4)?])
}

/// What round 2 did and what the read-back found.
#[derive(Debug, Default)]
pub struct Round2 {
    pub steps: Outcome,
    pub look: Look,
}

/// Round 2 after opening the session. Fails only before the first write.
pub async fn round2_on(
    s: &Arc<PtpSession>,
    stamp: &str,
    tracks: &[PathBuf; 5],
    timeout: Duration,
    pause: Duration,
) -> Result<Round2> {
    check_look_stamp(stamp)?;
    let limit = timeout * 2 + Duration::from_secs(30);
    let (sid, music) = storage_and_music(s).await?;
    let folder = round2_folder(stamp);
    let n_name = round2_list_name('N', stamp);
    let r_name = round2_list_name('R', stamp);
    let names = [folder.as_str(), n_name.as_str(), r_name.as_str()];
    let mut nameless = Vec::new();
    let in_music = children(s, sid, Some(music.handle), &mut nameless).await?;
    if let Some(taken) = in_music
        .iter()
        .find(|o| names.contains(&o.filename.as_str()))
    {
        return Err(refuse(format!(
            "Music/{} already exists; the probe never sends to a used name",
            taken.filename
        )));
    }
    let track_bytes: Vec<Vec<u8>> = tracks
        .iter()
        .map(std::fs::read)
        .collect::<std::io::Result<_>>()?;
    let mut r2 = Round2::default();
    let out = &mut r2.steps;

    println!();
    println!("round 2, writing, stamp {stamp}:");
    let folder_path = format!("Music/{folder}");
    let (folder_handle, _) = send(
        s,
        out,
        sid,
        music.handle,
        &folder_path,
        FORMAT_ASSOCIATION,
        &[],
        false,
        limit,
    )
    .await;
    for (i, (file, _)) in round2_tracks().iter().enumerate() {
        let path = format!("{folder_path}/{file}");
        let Some(parent) = folder_handle else {
            skip(out, format!("send {path}"), "the folder was not made");
            continue;
        };
        send(
            s,
            out,
            sid,
            parent,
            &path,
            FORMAT_MP3,
            &track_bytes[i],
            true,
            limit,
        )
        .await;
    }
    let n = list_n_bytes(stamp);
    println!("  list N content: {}", escaped_lines(&n).concat());
    let n_path = format!("Music/{n_name}");
    send(
        s,
        out,
        sid,
        music.handle,
        &n_path,
        FORMAT_M3U_PLAYLIST,
        &n,
        true,
        limit,
    )
    .await;

    // R: send, read back, delete, check it is gone, send again with the other order.
    let r1 = list_r_bytes(stamp, 1);
    let r2_bytes = list_r_bytes(stamp, 2);
    let r_path = format!("Music/{r_name}");
    println!(
        "  list R version 1 content: {}",
        escaped_lines(&r1).concat()
    );
    let (r_handle, r_ok) = send(
        s,
        out,
        sid,
        music.handle,
        &r_path,
        FORMAT_M3U_PLAYLIST,
        &r1,
        true,
        limit,
    )
    .await;
    let what2 = format!("SendObjectInfo {r_path} again (version 2)");
    match r_handle {
        None => skip(out, what2, "version 1 was not made"),
        Some(h) => {
            if r_ok {
                println!();
                println!("R version 1 as the watch has it now:");
                let mut nameless = Vec::new();
                let now = children(s, sid, Some(music.handle), &mut nameless)
                    .await
                    .unwrap_or_default();
                let folders: Vec<LookFolder> = Vec::new();
                look_list(
                    s,
                    &now,
                    "R1",
                    r_name.as_str(),
                    Some(&r1),
                    &folders,
                    limit,
                    pause,
                )
                .await;
            }
            let deleted = match list_info(s, h, r_name.as_str()).await {
                Err(e) => {
                    let msg = format!("{e:#}");
                    skip(
                        out,
                        format!("DeleteObject {r_path} (handle {:#x})", h.0),
                        &msg,
                    );
                    false
                }
                Ok(_) => attempt(
                    out,
                    format!("DeleteObject {r_path} (handle {:#x})", h.0),
                    limit,
                    s.delete_object(h),
                )
                .await
                .is_some(),
            };
            let mut nameless = Vec::new();
            let still = match children(s, sid, Some(music.handle), &mut nameless).await {
                Ok(list) => list.iter().any(|o| o.filename == r_name.as_str()),
                Err(e) => {
                    println!("  listing Music/ after the delete failed: {e:#}");
                    true
                }
            };
            println!(
                "  Music/ after DeleteObject: {r_name} {}",
                if still {
                    "STILL LISTED"
                } else {
                    "gone from the listing"
                }
            );
            if !deleted || still {
                skip(
                    out,
                    what2,
                    "R is not gone; sending a name that is on the watch can burn it (research check 9)",
                );
            } else {
                println!(
                    "  list R version 2 content: {}",
                    escaped_lines(&r2_bytes).concat()
                );
                send(
                    s,
                    out,
                    sid,
                    music.handle,
                    &r_path,
                    FORMAT_M3U_PLAYLIST,
                    &r2_bytes,
                    true,
                    limit,
                )
                .await;
            }
        }
    }

    println!();
    println!("round 2, reading back:");
    let mut nameless = Vec::new();
    let in_music = children(s, sid, Some(music.handle), &mut nameless)
        .await
        .unwrap_or_else(|e| {
            println!("  listing Music/ failed: {e:#}");
            Vec::new()
        });
    if let Some(f) = look_folder(s, sid, &in_music, folder.as_str())
        .await
        .unwrap_or_else(|e| {
            println!("  listing {folder}/ failed: {e:#}");
            None
        })
    {
        r2.look.folders.push(f);
    }
    for (label, name, sent) in [("N", &n_name, &n), ("R", &r_name, &r2_bytes)] {
        let found = look_list(
            s,
            &in_music,
            label,
            name.as_str(),
            Some(sent),
            &r2.look.folders,
            limit,
            pause,
        )
        .await;
        r2.look.lists.extend(found);
    }
    let refused: Vec<&StepRecord> = r2
        .steps
        .steps
        .iter()
        .filter(|s| s.answer != Answer::Ok)
        .collect();
    println!();
    println!("steps not answered OK: {}", refused.len());
    for st in refused {
        println!("  {} -> {}", st.what, st.answer);
    }
    Ok(r2)
}

/// `gmm-probe playlist-test --round2`.
pub async fn round2(opts: &Opts) -> Result<()> {
    let stamp = stamp_now();
    let tmp = tempfile::tempdir()?;
    let tracks = timed("generate five 5 s MP3s with ffmpeg", || {
        make_round2_tracks(tmp.path(), &stamp)
    })?;
    let (s, _info) = open_ptp(opts).await?;
    let s = Arc::new(s);
    let result = round2_on(&s, &stamp, &tracks, opts.timeout, READ_PAUSE).await;
    if let Ok(s) = Arc::try_unwrap(s) {
        let _ = s.close().await;
    }
    let r2 = result?;
    print_summary(&stamp, &r2.look);
    println!();
    println!("next: unplug, let the watch index, look at the playlist menu for");
    println!("      gmm-probe-{stamp}-pl2-N and -R: which tracks show, in which order, and what");
    println!("      happens at the missing entry. Plug in again, then");
    println!("      `gmm-probe playlist-test --look {stamp}`, and finally");
    println!("      `gmm-probe delete-test --stamp {stamp}`.");
    Ok(())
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
    println!("      then remove it all with `gmm-probe delete-test --stamp {stamp}`.");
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
        crate::writes::delete_test(&opts, &[], true, &[])
            .await
            .unwrap();
        let left: Vec<String> = std::fs::read_dir(&music)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("gmm-probe-"))
            .collect();
        assert_eq!(left, Vec::<String>::new());
    }

    #[test]
    fn escaped_lines_show_line_ends_a_byte_order_mark_and_odd_bytes() {
        assert_eq!(
            escaped_lines(b"\xEF\xBB\xBFab\r\ncd\n\\x\x01\t"),
            ["\\xef\\xbb\\xbfab\\r\\n", "cd\\n", "\\\\x\\x01\\t"]
        );
        assert_eq!(escaped_lines(b""), Vec::<String>::new());
        assert_eq!(escaped_lines(b"0mm\n"), ["0mm\\n"]);
    }

    #[test]
    fn a_difference_shows_the_bytes_read_back() {
        assert_eq!(describe_difference(b"ab\n", b"ab\n"), "same");
        assert_eq!(
            describe_difference(b"gm\r\n", b"0m\r\n"),
            "different at byte 0 (4 bytes sent, 4 read back); read back: 0m\\r\\n"
        );
        assert_eq!(
            describe_difference(b"a\nb\n", b"a\n"),
            "different at byte 2 (4 bytes sent, 2 read back); read back: a\\n"
        );
    }

    #[test]
    fn duplicates_tell_a_repeated_handle_from_a_repeated_name() {
        assert_eq!(
            duplicates(&[(7, "one.mp3"), (8, "two.mp3")]),
            Vec::<String>::new()
        );
        assert_eq!(
            duplicates(&[(7, "one.mp3"), (8, "two.mp3"), (7, "one.mp3")]),
            ["handle 0x7 listed 2 times"]
        );
        assert_eq!(
            duplicates(&[(7, "one.mp3"), (8, "two.mp3"), (10, "one.mp3")]),
            ["name \"one.mp3\" on 2 handles: 0x7, 0xa"]
        );
    }

    #[test]
    fn look_refuses_anything_that_is_not_a_stamp() {
        assert!(check_look_stamp("20261213-220000").is_ok());
        for bad in [
            "",
            "2026",
            "20261213-22000",
            "20261213_220000",
            "../Music",
            "20261213-220000-pl",
        ] {
            let err = check_look_stamp(bad).unwrap_err();
            assert!(
                err.downcast_ref::<crate::transfer::GuardRefusal>()
                    .is_some(),
                "{bad:?}"
            );
        }
    }

    async fn virtual_session(dir: &Path) -> Arc<PtpSession> {
        use crate::watch::{seed_virtual, virtual_config};
        use mtp_rs::transport::virtual_device::VirtualTransport;
        seed_virtual(dir).unwrap();
        let mut cfg = virtual_config(dir);
        cfg.serial = format!("playlist-look-{}", dir.display());
        cfg.watch_backing_dirs = false;
        cfg.send_object_answer_delay = Duration::ZERO;
        let transport: Arc<dyn mtp_rs::transport::Transport> = Arc::new(VirtualTransport::new(cfg));
        Arc::new(PtpSession::open(transport, 1).await.unwrap())
    }

    #[tokio::test]
    async fn look_reads_back_what_the_write_run_left_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let s = virtual_session(dir.path()).await;
        let audio = tempfile::tempdir().unwrap();
        let tracks = make_tracks(audio.path(), STAMP).unwrap();
        let all = [Form::A, Form::B, Form::C, Form::D];
        let timeout = Duration::from_secs(10);
        run_on(&s, STAMP, &all, &tracks, true, timeout)
            .await
            .unwrap();
        let music = dir.path().join("Music");
        let before: Vec<_> = std::fs::read_dir(&music)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();

        let look = look_on(&s, STAMP, timeout, Duration::ZERO).await.unwrap();

        assert_eq!(look.folders.len(), 1, "only the first run's folder");
        let folder = &look.folders[0].entries;
        let mut names: Vec<&str> = folder.iter().map(|e| e.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["one.mp3", "three.mp3", "two.mp3"]);
        let entries: Vec<(u32, &str)> =
            folder.iter().map(|e| (e.handle, e.name.as_str())).collect();
        assert_eq!(duplicates(&entries), Vec::<String>::new());
        let labels: Vec<&str> = look.lists.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(labels, ["A", "B", "C", "D"]);
        for (l, form) in look.lists.iter().zip(all) {
            let want = list_bytes(form, STAMP, TRACK_SECONDS).unwrap_or_default();
            assert_eq!(l.bytes.as_deref(), Some(want.as_slice()), "{form:?}");
            assert!(l.settled, "{form:?}");
            assert_eq!(l.size, want.len() as u64, "{form:?}");
            // The virtual device has no references.
            let refs = l.refs.as_ref().unwrap_err();
            assert!(refs.contains("0x2005"), "{form:?}: {refs}");
        }
        let after: Vec<_> = std::fs::read_dir(&music)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(before, after, "look must write nothing");
    }

    #[tokio::test]
    async fn look_refuses_a_bad_stamp_before_connecting() {
        let dir = tempfile::tempdir().unwrap();
        let vw = dir.path().join("vw");
        let opts = Opts {
            timeout: Duration::from_secs(10),
            virtual_dir: Some(vw.clone()),
            use_prop_list: true,
        };
        let err = look(&opts, "../Music").await.unwrap_err();
        assert!(
            err.downcast_ref::<crate::transfer::GuardRefusal>()
                .is_some(),
            "{err}"
        );
        assert!(!vw.exists(), "the virtual watch must not even be opened");
    }

    #[test]
    fn round2_track_names_carry_the_hard_cases_and_one_is_120_characters() {
        let names: Vec<&str> = round2_tracks().iter().map(|t| t.0).collect();
        assert_eq!(
            names,
            [
                "01 With Space.mp3",
                "02 Rock & Roll (Live), Pt. 1.mp3",
                "03 It's #1.mp3",
                "04 Mot\u{f6}rhead \u{c7}a va.mp3",
                "05 A Very Long Track Name With Filler Words To See How The Watch Copes With Long File Names In Its Playlists Too, Ok.mp3",
            ]
        );
        assert_eq!(names[4].chars().count(), 120);
        let titles: Vec<&str> = round2_tracks().iter().map(|t| t.1).collect();
        assert_eq!(
            titles,
            ["R2 one", "R2 two", "R2 three", "R2 four", "R2 five"]
        );
    }

    #[test]
    fn round2_names_are_probe_names() {
        assert_eq!(
            round2_folder(STAMP).as_str(),
            "gmm-probe-20261213-220000-pl2"
        );
        assert_eq!(
            round2_list_name('N', STAMP).as_str(),
            "gmm-probe-20261213-220000-pl2-N.m3u8"
        );
        assert_eq!(
            round2_list_name('R', STAMP).as_str(),
            "gmm-probe-20261213-220000-pl2-R.m3u8"
        );
    }

    #[test]
    fn list_n_is_form_a_with_the_missing_entry_third_and_utf8_names() {
        let want = "Music/gmm-probe-20261213-220000-pl2/01 With Space.mp3\n\
                    Music/gmm-probe-20261213-220000-pl2/02 Rock & Roll (Live), Pt. 1.mp3\n\
                    Music/gmm-probe-20261213-220000-pl2/99 Not There.mp3\n\
                    Music/gmm-probe-20261213-220000-pl2/03 It's #1.mp3\n\
                    Music/gmm-probe-20261213-220000-pl2/04 Mot\u{f6}rhead \u{c7}a va.mp3\n\
                    Music/gmm-probe-20261213-220000-pl2/05 A Very Long Track Name With Filler Words To See How The Watch Copes With Long File Names In Its Playlists Too, Ok.mp3\n";
        let got = list_n_bytes(STAMP);
        assert_eq!(String::from_utf8(got.clone()).unwrap(), want);
        // The non-ASCII name as UTF-8 bytes, no byte-order mark.
        let four: &[u8] = b"04 Mot\xc3\xb6rhead \xc3\x87a va.mp3\n";
        assert!(got.windows(four.len()).any(|w| w == four));
        assert!(!got.starts_with(&[0xEF, 0xBB, 0xBF]));
    }

    #[test]
    fn list_r_has_two_versions_in_opposite_order() {
        assert_eq!(
            list_r_bytes(STAMP, 1),
            b"Music/gmm-probe-20261213-220000-pl2/01 With Space.mp3\n\
              Music/gmm-probe-20261213-220000-pl2/02 Rock & Roll (Live), Pt. 1.mp3\n"
        );
        assert_eq!(
            list_r_bytes(STAMP, 2),
            b"Music/gmm-probe-20261213-220000-pl2/02 Rock & Roll (Live), Pt. 1.mp3\n\
              Music/gmm-probe-20261213-220000-pl2/01 With Space.mp3\n"
        );
    }

    fn scripted(
        reads: Vec<std::result::Result<&'static [u8], (usize, &'static str)>>,
    ) -> impl FnMut() -> std::future::Ready<TryRead> {
        let mut reads = std::collections::VecDeque::from(reads);
        move || {
            let r = reads.pop_front().expect("read more often than scripted");
            std::future::ready(TryRead {
                info: "info".to_string(),
                result: r.map(|b| b.to_vec()).map_err(|(n, e)| (n, e.to_string())),
            })
        }
    }

    #[tokio::test]
    async fn reading_stops_when_two_reads_in_a_row_agree() {
        let got = read_until_settled(
            scripted(vec![
                Err((5, "Incomplete data container")),
                Ok(b"aaa"),
                Ok(b"bb"),
                Ok(b"bb"),
                Ok(b"cc"),
            ]),
            5,
            Duration::ZERO,
        )
        .await;
        assert_eq!(
            got,
            Settled {
                lines: vec![
                    "try 1: stopped after 5 B: Incomplete data container; info".to_string(),
                    "try 2: 3 B, first complete read; info".to_string(),
                    "try 3: 2 B, different from the try before; info".to_string(),
                    "try 4: 2 B, same as the try before; info".to_string(),
                ],
                bytes: Some(b"bb".to_vec()),
                settled: true,
            }
        );
    }

    #[tokio::test]
    async fn reading_gives_up_after_the_last_try() {
        let got = read_until_settled(
            scripted(vec![Ok(b"a"), Ok(b"b"), Err((1, "x")), Ok(b"b")]),
            4,
            Duration::ZERO,
        )
        .await;
        assert_eq!(got.lines.len(), 4);
        assert_eq!(
            got.lines[3],
            "try 4: 1 B, same as the last complete read, but not the try before; info"
        );
        assert_eq!(got.bytes, Some(b"b".to_vec()));
        assert!(!got.settled);
        let none = read_until_settled(scripted(vec![Err((0, "x"))]), 1, Duration::ZERO).await;
        assert_eq!(none.bytes, None);
        assert!(!none.settled);
    }

    #[tokio::test]
    async fn round2_writes_real_names_replaces_r_and_look_and_delete_handle_it() {
        let dir = tempfile::tempdir().unwrap();
        let s = virtual_session(dir.path()).await;
        let audio = tempfile::tempdir().unwrap();
        let tracks = make_round2_tracks(audio.path(), STAMP).unwrap();
        let timeout = Duration::from_secs(10);

        let r2 = round2_on(&s, STAMP, &tracks, timeout, Duration::ZERO)
            .await
            .unwrap();

        let music = dir.path().join("Music");
        let folder = music.join("gmm-probe-20261213-220000-pl2");
        for (file, _) in round2_tracks() {
            let bytes = std::fs::read(folder.join(file)).unwrap();
            assert!(bytes.starts_with(b"ID3"), "{file:?}");
        }
        assert_eq!(
            std::fs::read(music.join("gmm-probe-20261213-220000-pl2-N.m3u8")).unwrap(),
            list_n_bytes(STAMP)
        );
        // R was deleted and sent again: version 2 is what is there.
        assert_eq!(
            std::fs::read(music.join("gmm-probe-20261213-220000-pl2-R.m3u8")).unwrap(),
            list_r_bytes(STAMP, 2)
        );
        assert_eq!(r2.steps.answer("DeleteObject"), Some(&Answer::Ok));
        assert_eq!(
            r2.steps
                .answer("SendObjectInfo Music/gmm-probe-20261213-220000-pl2-R.m3u8 again"),
            None,
            "the second send is a plain SendObjectInfo step"
        );
        let r_sends = r2
            .steps
            .steps
            .iter()
            .filter(|st| {
                st.what
                    .starts_with("SendObjectInfo Music/gmm-probe-20261213-220000-pl2-R.m3u8")
            })
            .count();
        assert_eq!(r_sends, 2);
        let mut names: Vec<&str> = r2.look.folders[0]
            .entries
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        names.sort();
        let mut want: Vec<&str> = round2_tracks().iter().map(|t| t.0).collect();
        want.sort();
        assert_eq!(names, want);
        let labels: Vec<&str> = r2.look.lists.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(labels, ["N", "R"]);
        assert_eq!(r2.look.lists[0].bytes, Some(list_n_bytes(STAMP)));
        assert_eq!(r2.look.lists[1].bytes, Some(list_r_bytes(STAMP, 2)));

        // --look on a round-2 stamp finds the -pl2 folder and N and R, and nothing of round 1.
        let look = look_on(&s, STAMP, timeout, Duration::ZERO).await.unwrap();
        let folders: Vec<&str> = look.folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(folders, ["gmm-probe-20261213-220000-pl2"]);
        let labels: Vec<&str> = look.lists.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(labels, ["N", "R"]);

        // The same stamp again is refused before anything is written.
        let again = round2_on(&s, STAMP, &tracks, timeout, Duration::ZERO).await;
        assert!(again
            .unwrap_err()
            .downcast_ref::<crate::transfer::GuardRefusal>()
            .is_some());

        // delete-test --all-probe-files removes all of it.
        let opts = Opts {
            timeout,
            virtual_dir: Some(dir.path().into()),
            use_prop_list: true,
        };
        crate::writes::delete_test(&opts, &[], true, &[])
            .await
            .unwrap();
        let left: Vec<String> = std::fs::read_dir(&music)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("gmm-probe-"))
            .collect();
        assert_eq!(left, Vec::<String>::new());
    }

    #[test]
    fn round3_names_are_probe_names_of_the_stamp() {
        let names = [
            round3_folder(STAMP).to_string(),
            round3_list_name('T', STAMP).to_string(),
            round3_list_name('U', STAMP).to_string(),
        ];
        assert_eq!(
            names,
            [
                "gmm-probe-20261213-220000-pl3",
                "gmm-probe-20261213-220000-pl3-T.m3u8",
                "gmm-probe-20261213-220000-pl3-U.m3u8",
            ]
        );
        for n in &names {
            assert!(crate::names::is_probe_name(n), "{n}");
            assert!(crate::names::matches_stamp(n, STAMP), "{n}");
        }
    }

    #[test]
    fn list_t_names_one_three_times_never_twice_in_a_row() {
        assert_eq!(
            String::from_utf8(list_t_bytes(STAMP)).unwrap(),
            "Music/gmm-probe-20261213-220000-pl3/one.mp3\n\
             Music/gmm-probe-20261213-220000-pl3/two.mp3\n\
             Music/gmm-probe-20261213-220000-pl3/one.mp3\n\
             Music/gmm-probe-20261213-220000-pl3/three.mp3\n\
             Music/gmm-probe-20261213-220000-pl3/one.mp3\n"
        );
    }

    #[test]
    fn list_u_names_two_twice_in_a_row() {
        assert_eq!(
            String::from_utf8(list_u_bytes(STAMP)).unwrap(),
            "Music/gmm-probe-20261213-220000-pl3/two.mp3\n\
             Music/gmm-probe-20261213-220000-pl3/two.mp3\n"
        );
    }

    #[tokio::test]
    async fn round3_writes_repeats_and_look_and_stamp_delete_handle_it() {
        let dir = tempfile::tempdir().unwrap();
        let s = virtual_session(dir.path()).await;
        let audio = tempfile::tempdir().unwrap();
        let tracks = make_round3_tracks(audio.path(), STAMP).unwrap();
        let timeout = Duration::from_secs(10);

        let r3 = round3_on(&s, STAMP, &tracks, timeout, Duration::ZERO)
            .await
            .unwrap();

        let music = dir.path().join("Music");
        let folder = music.join("gmm-probe-20261213-220000-pl3");
        for (file, _) in ROUND3_TRACKS {
            let bytes = std::fs::read(folder.join(file)).unwrap();
            assert!(bytes.starts_with(b"ID3"), "{file:?}");
        }
        assert_eq!(
            std::fs::read(music.join("gmm-probe-20261213-220000-pl3-T.m3u8")).unwrap(),
            list_t_bytes(STAMP)
        );
        assert_eq!(
            std::fs::read(music.join("gmm-probe-20261213-220000-pl3-U.m3u8")).unwrap(),
            list_u_bytes(STAMP)
        );
        assert!(r3.steps.steps.iter().all(|st| st.answer == Answer::Ok));
        assert_eq!(r3.look.folders.len(), 1);
        assert_eq!(r3.look.folders[0].entries.len(), 3);
        let labels: Vec<&str> = r3.look.lists.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(labels, ["T", "U"]);
        assert_eq!(r3.look.lists[0].bytes, Some(list_t_bytes(STAMP)));
        assert_eq!(r3.look.lists[1].bytes, Some(list_u_bytes(STAMP)));
        assert!(r3.look.lists.iter().all(|l| l.settled));

        // --look on a round-3 stamp finds the -pl3 folder and T and U only.
        let look = look_on(&s, STAMP, timeout, Duration::ZERO).await.unwrap();
        let folders: Vec<&str> = look.folders.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(folders, ["gmm-probe-20261213-220000-pl3"]);
        let labels: Vec<&str> = look.lists.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(labels, ["T", "U"]);

        // The same stamp again is refused before anything is written.
        let again = round3_on(&s, STAMP, &tracks, timeout, Duration::ZERO).await;
        assert!(again
            .unwrap_err()
            .downcast_ref::<crate::transfer::GuardRefusal>()
            .is_some());

        // delete-test --stamp removes all of it.
        let opts = Opts {
            timeout,
            virtual_dir: Some(dir.path().into()),
            use_prop_list: true,
        };
        crate::writes::delete_test(&opts, &[], false, &[STAMP.to_string()])
            .await
            .unwrap();
        let left: Vec<String> = std::fs::read_dir(&music)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("gmm-probe-"))
            .collect();
        assert_eq!(left, Vec::<String>::new());
    }
}
