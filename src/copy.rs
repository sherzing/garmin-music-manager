//! The copy (spec C1 to C10): picks in, a plan and then a result out.
//!
//! [`plan`] says what a copy of the picks would do: how many files, how many
//! bytes, the free space left afterwards, what is already on the watch, what
//! needs converting, whether it fits. [`run`] does it through the watch port,
//! file by file, and keeps [`Progress`] up to date as it goes.
//!
//! Files the watch cannot play are converted to MP3 during the run
//! ([`Action::Convert`]), into a temp file that is removed after its send.
//! Without ffmpeg they are planned as [`Action::NeedsConverting`] and left
//! out, and the rest still copies.

use std::collections::HashMap;
use std::path::PathBuf;

use serde::Serialize;

use crate::convert::{Converter, TempFile};
use crate::library::{AudioFile, Kind, Library, Unit};
use crate::on_watch::Matches;
use crate::store::{Copied, SendEnd, Sending};
use crate::watch::{Handle, Object, Session, Space, Stop, WatchError, WatchFile, audio_files};

/// The watch as it is now: its space and its audio files.
#[derive(Clone, Debug)]
pub struct WatchNow {
    pub space: Space,
    pub files: Vec<WatchFile>,
}

/// Reads the watch's space and audio files.
pub fn look(session: &mut dyn Session, stop: &Stop) -> Result<WatchNow, WatchError> {
    Ok(WatchNow {
        space: session.space(stop)?,
        files: audio_files(session, stop)?.files,
    })
}

/// Whether the sent copy of an episode or a book file gets its kind as its
/// genre (`Podcast`, `Audiobook`), so the watch files it under that kind
/// (spec C4). Whether the watch needs this is open until the probe has run
/// on the real watch: this is the one place to switch it off.
pub const KIND_TAG: bool = true;

/// The genre the sent copy of a file of `kind` gets: none for music, which
/// keeps its own.
fn kind_genre(kind: Kind) -> Option<&'static str> {
    if !KIND_TAG {
        return None;
    }
    match kind {
        Kind::Music => None,
        Kind::Podcast => Some("Podcast"),
        Kind::Audiobook => Some("Audiobook"),
    }
}

/// What the copy works with besides the library and the watch.
#[derive(Clone, Debug)]
pub struct Tools {
    /// ffmpeg, for files the watch cannot play.
    pub converter: Converter,
    /// Where the files the copy sends from, other than library files, are
    /// made. Each is removed after its send.
    pub temp_folder: PathBuf,
}

/// The number of audio files above which the watch may not list them all
/// (spec C10, to be confirmed by the probe).
pub const FILE_LIMIT: usize = 500;

/// The step in which the watch's free space goes down: each file takes a
/// whole number of these (found by the probe: a file of 81,379 bytes took
/// 98,304).
pub const WATCH_STEP: u64 = 32 * 1024;

/// The space a file of `size` bytes takes on the watch.
fn on_watch_size(size: u64) -> u64 {
    size.div_ceil(WATCH_STEP) * WATCH_STEP
}

/// What the copy does with one library file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Copied as it is.
    Copy,
    /// Converted to MP3, then copied.
    Convert,
    /// Already on the watch: skipped.
    AlreadyOnWatch,
    /// The watch cannot play it as it is, and there is no ffmpeg to convert
    /// it: left out.
    NeedsConverting,
}

/// One library file of a planned item.
#[derive(Clone, Debug, Serialize)]
pub struct PlannedFile {
    pub id: String,
    pub title: String,
    /// Bytes to send: an estimate for a file to convert.
    pub size: u64,
    /// Whether `size` is an estimate (the file is converted first).
    pub estimated: bool,
    pub action: Action,
    /// The library file.
    #[serde(skip)]
    pub path: PathBuf,
    /// Its format, as the library gives it.
    #[serde(skip)]
    pub format: String,
    /// The folders below the watch's folder for the kind, as named in the
    /// library (made safe for the watch when copied).
    #[serde(skip)]
    pub folders: Vec<String>,
}

/// One pick: an album, a track, a show, an episode, a book or a file of one.
#[derive(Clone, Debug, Serialize)]
pub struct PlannedItem {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub files: Vec<PlannedFile>,
}

/// What a copy of the picks would do.
#[derive(Clone, Debug, Serialize)]
pub struct Plan {
    pub items: Vec<PlannedItem>,
    /// Files to copy, converted or as they are.
    pub files: usize,
    /// Of those, the files converted first.
    pub converting: usize,
    /// Bytes the copy takes on the watch: each file rounded up to
    /// [`WATCH_STEP`]. The sizes of the files themselves are in `items`.
    pub bytes: u64,
    /// Whether `bytes` holds estimates: the sizes of files to convert.
    pub estimated: bool,
    /// Free space on the watch now.
    pub free: u64,
    /// Free space after the copy; 0 when it does not fit.
    pub free_after: u64,
    pub fits: bool,
    /// How many bytes too much, when it does not fit; else 0.
    pub short_by: u64,
    /// Files skipped because they are on the watch already.
    pub already_on_watch: usize,
    /// Files left out because they need converting and there is no ffmpeg.
    pub needs_converting: usize,
    /// Why files that need converting are left out, when some are.
    pub convert_note: Option<String>,
    /// Audio files on the watch after the copy.
    pub watch_files_after: usize,
    /// Set when the copy takes the watch past [`FILE_LIMIT`] audio files.
    pub warning: Option<String>,
    /// One line for the UI: what Copy does, or why it is off.
    pub message: String,
}

/// Why there is no plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlanError {
    /// No pick unit or library file has this id.
    Unknown(String),
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanError::Unknown(id) => write!(f, "Nothing with id {id} in the library."),
        }
    }
}

impl std::error::Error for PlanError {}

/// A pick, resolved: its name, kind and files, each with its watch folders.
struct Resolved<'a> {
    id: &'a str,
    kind: Kind,
    name: String,
    files: Vec<(&'a AudioFile, Vec<String>)>,
}

/// The folders below `Music` for a track of `album` (by name and artist).
fn album_folders(artist: Option<&str>, artists_mixed: bool, album: &str) -> Vec<String> {
    let artist = match artist {
        Some(artist) => Some(artist),
        None if artists_mixed => Some("Various Artists"),
        None => None,
    };
    artist
        .into_iter()
        .chain(std::iter::once(album))
        .map(str::to_string)
        .collect()
}

/// The folders below `Music` for a loose track: artist and album from the
/// tags, as far as it has them.
fn loose_folders(track: &AudioFile) -> Vec<String> {
    [&track.tags.artist, &track.tags.album]
        .into_iter()
        .flatten()
        .cloned()
        .collect()
}

fn resolve<'a>(library: &'a Library, id: &'a str) -> Result<Resolved<'a>, PlanError> {
    let all = |files: &'a [AudioFile], folders: Vec<String>| {
        files
            .iter()
            .map(|f| (f, folders.clone()))
            .collect::<Vec<_>>()
    };
    if let Some(unit) = library.unit(id) {
        let (name, files) = match unit {
            Unit::Album(album) => (
                album.name.clone(),
                all(
                    &album.tracks,
                    album_folders(album.artist.as_deref(), album.artists_mixed, &album.name),
                ),
            ),
            Unit::Track(track) => (track.title.clone(), vec![(track, loose_folders(track))]),
            Unit::Show(show) => (
                show.name.clone(),
                all(&show.episodes, vec![show.name.clone()]),
            ),
            Unit::Book(book) => (
                book.title.clone(),
                all(&book.files, vec![book.title.clone()]),
            ),
        };
        return Ok(Resolved {
            id,
            kind: unit.kind(),
            name,
            files,
        });
    }
    for unit in library.units() {
        let (files, folders): (&[AudioFile], Vec<String>) = match unit {
            Unit::Album(album) => (
                &album.tracks,
                album_folders(album.artist.as_deref(), album.artists_mixed, &album.name),
            ),
            Unit::Track(_) => continue,
            Unit::Show(show) => (&show.episodes, vec![show.name.clone()]),
            Unit::Book(book) => (&book.files, vec![book.title.clone()]),
        };
        if let Some(file) = files.iter().find(|f| f.id == id) {
            return Ok(Resolved {
                id,
                kind: unit.kind(),
                name: file.title.clone(),
                files: vec![(file, folders)],
            });
        }
    }
    Err(PlanError::Unknown(id.to_string()))
}

/// Plans a copy of `picks` (ids of albums, tracks, shows, episodes, books or
/// book files) onto the watch as it is `now`. `copied` is the copy record.
/// A file picked twice is planned once.
pub fn plan(
    library: &Library,
    picks: &[String],
    now: &WatchNow,
    copied: &[Copied],
    tools: &Tools,
) -> Result<Plan, PlanError> {
    let can_convert = tools.converter.ffmpeg().is_some();
    let matches = Matches::new(library, &now.files, copied);
    let mut seen = std::collections::HashSet::new();
    let mut items = Vec::new();
    for id in picks {
        let resolved = resolve(library, id)?;
        let files: Vec<PlannedFile> = resolved
            .files
            .into_iter()
            .filter(|(file, _)| seen.insert(file.id.clone()))
            .map(|(file, folders)| {
                let action = if matches.has(file) {
                    Action::AlreadyOnWatch
                } else if file.needs_converting && can_convert {
                    Action::Convert
                } else if file.needs_converting {
                    Action::NeedsConverting
                } else {
                    Action::Copy
                };
                let estimated = action == Action::Convert;
                PlannedFile {
                    id: file.id.clone(),
                    title: file.title.clone(),
                    size: if estimated {
                        converted_size(file)
                    } else {
                        file.size
                    },
                    estimated,
                    action,
                    path: file.path.clone(),
                    format: file.format.clone(),
                    folders,
                }
            })
            .collect();
        if files.is_empty() {
            continue;
        }
        items.push(PlannedItem {
            id: resolved.id.to_string(),
            kind: resolved.kind,
            name: resolved.name,
            files,
        });
    }
    let all_files = || items.iter().flat_map(|i| &i.files);
    let count = |action: Action| all_files().filter(|f| f.action == action).count();
    let sent = |f: &&PlannedFile| matches!(f.action, Action::Copy | Action::Convert);
    let files = all_files().filter(sent).count();
    let bytes: u64 = all_files()
        .filter(sent)
        .map(|f| on_watch_size(f.size))
        .sum();
    let free = now.space.free;
    let fits = bytes <= free;
    let short_by = bytes.saturating_sub(free);
    let watch_files_after = now.files.len() + files;
    let warning = (watch_files_after > FILE_LIMIT).then(|| {
        format!(
            "After this copy the watch holds {watch_files_after} audio files. \
             It may not list more than {FILE_LIMIT}."
        )
    });
    let converting = count(Action::Convert);
    let estimated = converting > 0;
    let about = if estimated { "about " } else { "" };
    let message = if !fits {
        format!(
            "Does not fit: {about}{} too much. {about}{} to copy, {} free.",
            size_text(short_by),
            size_text(bytes),
            size_text(free)
        )
    } else if files == 0 {
        "Nothing to copy.".to_string()
    } else if estimated {
        format!(
            "About {} free after the copy. Converted sizes are estimates.",
            size_text(free - bytes)
        )
    } else {
        format!("{} free after the copy.", size_text(free - bytes))
    };
    let plan = Plan {
        files,
        converting,
        bytes,
        estimated,
        free,
        free_after: free.saturating_sub(bytes),
        fits,
        short_by,
        already_on_watch: count(Action::AlreadyOnWatch),
        needs_converting: count(Action::NeedsConverting),
        convert_note: (count(Action::NeedsConverting) > 0)
            .then(|| tools.converter.note().map(str::to_string))
            .flatten(),
        watch_files_after,
        warning,
        message,
        items,
    };
    Ok(plan)
}

/// The estimated size of `file` converted to MP3 (VBR quality 2, about
/// 190 kbit/s), as a share of its size: about a third of a lossless file
/// (FLAC, ALAC) and more than a lossy one, which is usually smaller per
/// second (Ogg Vorbis and WMA by half again, Opus two and a half times).
/// Rounded up. The run uses the real size.
fn converted_size(file: &AudioFile) -> u64 {
    let percent: u64 = match file.format.as_str() {
        "flac" | "alac" => 30,
        "opus" => 250,
        _ => 150,
    };
    (file.size * percent).div_ceil(100)
}

/// A size for people: `512 B`, `1.5 kB`, `12.3 MB`, `1.2 GB` (powers of 1000,
/// like the watch's storage screen).
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["kB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 999.95 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// Where a copy is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// No copy yet.
    #[default]
    Idle,
    Running,
    /// Ran to the end. Single files may still have failed.
    Done,
    /// Cancelled: stopped after the file it was on.
    Cancelled,
    /// Broke part-way: the watch was unplugged or stopped answering.
    Stopped,
    /// Did not start: the picks do not fit, or there is no watch.
    Refused,
}

/// Where a file or an item is in the copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Waiting,
    Converting,
    Copying,
    Checking,
    Done,
    Failed,
    /// Left as it was: the copy was cancelled before it got there.
    NotCopied,
    /// Skipped: it is on the watch already.
    AlreadyOnWatch,
    /// Left out: the watch cannot play it as it is, and there is no ffmpeg.
    NeedsConverting,
}

/// One library file in a copy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FileReport {
    pub id: String,
    pub title: String,
    pub size: u64,
    pub step: Step,
    /// Where it went on the watch, once it is there.
    pub watch_path: Option<String>,
    /// Why it failed.
    pub why: Option<String>,
}

/// One pick in a copy, with its files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ItemReport {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    /// Follows from the steps of its files.
    pub step: Step,
    /// Why it failed: the reason of its first failed file.
    pub why: Option<String>,
    pub files: Vec<FileReport>,
}

/// Files and bytes, to copy and done.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    /// Files to copy (not counting those already on the watch or needing
    /// converting).
    pub files: usize,
    pub files_done: usize,
    pub bytes: u64,
    /// Bytes of the files sent so far (counted when a send ends).
    pub bytes_done: u64,
}

/// A copy as the UI shows it: one polled response draws the tray.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    pub state: RunState,
    pub items: Vec<ItemReport>,
    pub totals: Totals,
    /// Picks with something to copy, and how many of them are done.
    pub copied: usize,
    pub of: usize,
    /// One line: `7 of 9 copied.`, or why the copy did not start.
    pub line: String,
    /// Set once a file was copied: the watch indexes new files only after it
    /// is unplugged.
    pub unplug: Option<String>,
    /// Why the copy stopped part-way or did not start.
    pub reason: Option<String>,
}

impl Report {
    /// The ids of the picks that failed: what Retry copies again.
    pub fn failed_ids(&self) -> Vec<String> {
        self.items
            .iter()
            .filter(|i| i.step == Step::Failed)
            .map(|i| i.id.clone())
            .collect()
    }
}

/// Why a file that needs converting was not copied.
const NO_FFMPEG: &str = "needs converting, and ffmpeg was not found";

/// Why a file that would be sent as it is was not sent: its bytes are not
/// audio of the kind its name says.
const NOT_AUDIO: &str = "the file does not read as audio; it was not sent";

/// Why such a file was not sent when ffmpeg was there to repair it: ffmpeg
/// could not read it, or what it made does not read as audio either.
const DAMAGED: &str = "the file is damaged and could not be repaired; it was not sent";

/// The line that tells to unplug the watch (spec C9).
pub const UNPLUG: &str = "Unplug the watch so it can index the new files.";

/// A copy's progress, shared between the run and whoever shows it. Clones
/// share the same progress.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    report: std::sync::Arc<std::sync::Mutex<Report>>,
    cancelled: Stop,
}

impl Progress {
    pub fn new() -> Progress {
        Progress::default()
    }

    /// The copy as it is now.
    pub fn report(&self) -> Report {
        self.report.lock().unwrap().clone()
    }

    /// Asks the copy to stop after the file it is on.
    pub fn cancel(&self) {
        self.cancelled.stop();
    }

    /// A progress that shows `plan` as about to run: every file waiting.
    pub fn waiting(plan: &Plan) -> Progress {
        let progress = Progress::new();
        progress.update(|r| start(r, plan));
        progress
    }

    /// Shows the copy as refused because of `why`.
    pub(crate) fn refuse(&self, why: String) {
        self.update(|r| refuse(r, why));
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.is_stopped()
    }

    fn update(&self, change: impl FnOnce(&mut Report)) {
        let mut report = self.report.lock().unwrap();
        change(&mut report);
    }
}

/// Copies `picks` onto the watch held in `session`, keeping `progress` up
/// to date, and adds each file to the copy record in `store` as soon as it
/// is checked on the watch. Gives the result, which `progress` also holds.
pub fn run(
    library: &Library,
    picks: &[String],
    session: &mut dyn Session,
    store: &crate::store::Store,
    tools: &Tools,
    progress: &Progress,
) -> Report {
    let stop = Stop::new();
    crate::convert::remove_left_over(&tools.temp_folder);
    // A failed clean-up leaves the note of the send under way for the next
    // time; the look below tells whether the watch is there.
    let _ = clean_up(session, store, &stop);
    let planned = look(session, &stop)
        .map_err(|e| e.to_string())
        .and_then(|now| {
            plan(library, picks, &now, store.kept().copied(), tools).map_err(|e| e.to_string())
        });
    let plan = match planned {
        Ok(plan) => plan,
        Err(why) => {
            progress.update(|r| refuse(r, why));
            return progress.report();
        }
    };
    if !plan.fits {
        progress.update(|r| refuse(r, plan.message.clone()));
        return progress.report();
    }
    progress.update(|r| start(r, &plan));
    let mut copier = Copier {
        session,
        store,
        progress,
        tools,
        stop,
        folders: HashMap::new(),
    };
    let mut end = RunState::Done;
    'items: for (item, planned) in plan.items.iter().enumerate() {
        for (file, planned_file) in planned.files.iter().enumerate() {
            if !matches!(planned_file.action, Action::Copy | Action::Convert) {
                continue;
            }
            if progress.is_cancelled() {
                progress.update(|r| {
                    for file in r.items.iter_mut().flat_map(|i| &mut i.files) {
                        if file.step == Step::Waiting {
                            file.step = Step::NotCopied;
                        }
                    }
                });
                end = RunState::Cancelled;
                break 'items;
            }
            let at = At { item, file };
            if let Err(broke) = copier.copy_file(planned.kind, planned_file, at) {
                let why = reason(&broke);
                progress.update(|r| {
                    for file in r.items.iter_mut().flat_map(|i| &mut i.files) {
                        if file.step == Step::Waiting {
                            file.step = Step::Failed;
                            file.why = Some(why.clone());
                        }
                    }
                    r.reason = Some(broke.to_string());
                });
                end = RunState::Stopped;
                break 'items;
            }
        }
    }
    progress.update(|r| {
        r.state = end;
        settle(r);
    });
    progress.report()
}

/// Settles a send that was under way when the program last let go of the
/// watch (cut off by an unplug, or the program ended before it noted the
/// end). The copy does this first; the app also does it whenever it takes
/// hold of the watch. What is at the noted path decides:
///
/// - nothing: the name is never used again;
/// - a file of exactly the full size: it arrived whole, so it is kept and
///   goes into the copy record;
/// - a smaller file: the part a cut-off send left, so it is removed and its
///   name never used again;
/// - a larger file, a folder, or any file when the note has no size (an
///   older state file): not this program's part, so it is left alone.
pub fn clean_up(
    session: &mut dyn Session,
    store: &crate::store::Store,
    stop: &Stop,
) -> Result<(), WatchError> {
    let Some(sending) = store.sending_now() else {
        return Ok(());
    };
    let end = match find(session, &sending.watch_path, stop)? {
        None => SendEnd::Gone,
        Some(object) if object.is_folder => SendEnd::LeftAlone,
        Some(object) => match (sending.size, &sending.library_id) {
            (Some(size), Some(library_id)) if object.size == size => SendEnd::Copied(Copied {
                library_id: library_id.clone(),
                watch_path: sending.watch_path.clone(),
                size,
                copied_at: now_secs(),
            }),
            (Some(size), _) if object.size < size => {
                session.delete(object.handle, stop)?;
                SendEnd::Gone
            }
            _ => SendEnd::LeftAlone,
        },
    };
    if let Err(error) = store.end_send(&sending.watch_path, end) {
        eprintln!("gmm: cannot keep the copy record: {error}");
    }
    Ok(())
}

/// The file or folder at `path` (folders by `/`) on the watch, names
/// compared without regard to case.
fn find(session: &mut dyn Session, path: &str, stop: &Stop) -> Result<Option<Object>, WatchError> {
    let mut handle = Handle::TOP;
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        let found = session
            .list(handle, stop)?
            .into_iter()
            .find(|o| (last || o.is_folder) && o.name.to_lowercase() == part.to_lowercase());
        match found {
            Some(object) if last => return Ok(Some(object)),
            Some(object) => handle = object.handle,
            None => return Ok(None),
        }
    }
    Ok(None)
}

/// Where a file is in the report.
#[derive(Clone, Copy)]
struct At {
    item: usize,
    file: usize,
}

/// The run's working state.
struct Copier<'a> {
    session: &'a mut dyn Session,
    store: &'a crate::store::Store,
    progress: &'a Progress,
    tools: &'a Tools,
    stop: Stop,
    /// Folders found or made so far, by their path in lower case.
    folders: HashMap<String, (Handle, String)>,
}

impl Copier<'_> {
    fn set(&self, at: At, step: Step, why: Option<String>) {
        self.progress.update(|r| {
            let file = &mut r.items[at.item].files[at.file];
            file.step = step;
            file.why = why;
            settle(r);
        });
    }

    /// Copies one file: into its folder, under a free name, then checks it
    /// by listing. Fails with the watch's error when the watch is gone or
    /// stopped answering: then the run cannot go on.
    fn copy_file(&mut self, kind: Kind, planned: &PlannedFile, at: At) -> Result<(), WatchError> {
        let first = if planned.action == Action::Convert {
            Step::Converting
        } else {
            Step::Copying
        };
        self.set(at, first, None);
        match self.send_and_check(kind, planned, at) {
            Ok(watch_path) => {
                self.progress.update(|r| {
                    let file = &mut r.items[at.item].files[at.file];
                    file.step = Step::Done;
                    file.watch_path = Some(watch_path);
                    r.totals.files_done += 1;
                    settle(r);
                });
                Ok(())
            }
            Err(Failure { why, breaks }) => {
                self.set(at, Step::Failed, Some(why));
                breaks.map_or(Ok(()), Err)
            }
        }
    }

    fn send_and_check(
        &mut self,
        kind: Kind,
        planned: &PlannedFile,
        at: At,
    ) -> Result<String, Failure> {
        let prepared = self.prepare(kind, planned, at)?;
        let unreadable =
            |e: std::io::Error| Failure::file(format!("cannot read the library file: {e}"));
        let mut source = std::fs::File::open(prepared.path()).map_err(unreadable)?;
        let size = source.metadata().map_err(unreadable)?.len();
        if size != planned.size {
            // A converted file's real size replaces the estimate.
            self.progress.update(|r| {
                r.totals.bytes = (r.totals.bytes + size).saturating_sub(planned.size);
                r.items[at.item].files[at.file].size = size;
            });
        }
        if prepared.temp.is_some() {
            // The plan's fit check used an estimate: check the real size.
            let free = self.session.space(&self.stop)?.free;
            // The watch takes it in whole steps, as the plan counted it.
            let needed = on_watch_size(size);
            if needed > free {
                let once = if planned.action == Action::Convert {
                    " once converted"
                } else {
                    ""
                };
                return Err(Failure::file(format!(
                    "does not fit on the watch{once}: {} needed, {} free",
                    size_text(needed),
                    size_text(free)
                )));
            }
        }
        self.set(at, Step::Copying, None);
        let (folder, folder_path) = self.folder(kind, &planned.folders)?;
        let name = safe_file_name(&prepared.name);
        let listed = self.session.list(folder, &self.stop)?;
        let taken: std::collections::HashSet<String> =
            listed.iter().map(|o| o.name.to_lowercase()).collect();
        let kept = self.store.kept();
        let name = free_name(&name, |candidate| {
            taken.contains(&candidate.to_lowercase())
                || kept.was_deleted(&format!("{folder_path}/{candidate}"))
        });
        let watch_path = format!("{folder_path}/{name}");
        let sending = Sending {
            watch_path: watch_path.clone(),
            library_id: Some(planned.id.clone()),
            size: Some(size),
        };
        if let Err(error) = self.store.begin_send(&sending) {
            return Err(Failure::file(format!(
                "cannot keep the copy record, so nothing was sent: {error}"
            )));
        }
        if let Err(error) = self
            .session
            .send(folder, &name, size, &mut source, &self.stop)
        {
            if !matches!(error, WatchError::Unplugged | WatchError::NoWatch) {
                // Removes what the send may have left. When the watch is
                // gone, the send under way stays noted for `clean_up`.
                let _ = clean_up(self.session, self.store, &self.stop);
            }
            return Err(error.into());
        }
        self.progress.update(|r| r.totals.bytes_done += size);
        self.set(at, Step::Checking, None);
        let listed = self.session.list(folder, &self.stop)?;
        match listed.iter().find(|o| o.name == name && !o.is_folder) {
            Some(object) if object.size == size => {}
            Some(object) => {
                let why = format!(
                    "the file on the watch has the wrong size ({} of {size} bytes)",
                    object.size
                );
                // Left on the watch only if the delete fails: then the
                // record of the send under way lets a later look remove it.
                if let Err(error) = self.session.delete(object.handle, &self.stop) {
                    return Err(Failure {
                        why: format!("{why}, and could not be removed: {}", reason(&error)),
                        breaks: breaks(&error).then_some(error),
                    });
                }
                self.note(&watch_path, SendEnd::Gone);
                return Err(Failure::file(why));
            }
            None => {
                self.note(&watch_path, SendEnd::Gone);
                return Err(Failure::file("the file did not arrive on the watch"));
            }
        }
        self.note(
            &watch_path,
            SendEnd::Copied(Copied {
                library_id: planned.id.clone(),
                watch_path: watch_path.clone(),
                size,
                copied_at: now_secs(),
            }),
        );
        Ok(watch_path)
    }

    /// What to send for `planned`, a file of `kind`: a temp file converted
    /// from it, a temp copy of it with its kind as its genre, or the library
    /// file as it is.
    fn prepare(&self, kind: Kind, planned: &PlannedFile, at: At) -> Result<Prepared, Failure> {
        let file_name = planned
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let genre = kind_genre(kind);
        let as_it_is = |temp: Option<TempFile>| Prepared {
            name: file_name.clone(),
            library_file: planned.path.clone(),
            temp,
        };
        if planned.action == Action::Convert {
            let temp = TempFile::new(&self.tools.temp_folder, "mp3").map_err(|e| {
                Failure::file(format!("cannot make a temp file to convert into: {e}"))
            })?;
            self.tools
                .converter
                .to_mp3(&planned.path, genre, &temp)
                .map_err(|why| Failure::file(format!("could not convert it: {why}")))?;
            let (stem, _) = split_extension(&file_name);
            return Ok(Prepared {
                name: format!("{stem}.mp3"),
                library_file: planned.path.clone(),
                temp: Some(temp),
            });
        }
        // Sent as it is: on the real watch a file under an audio name whose
        // bytes are not audio is kept as an object nobody can list or
        // delete, so it is never sent.
        if !crate::library::tags::reads_as_audio(&planned.path, &planned.format) {
            return self
                .repair(planned, genre, at)
                .map(|temp| as_it_is(Some(temp)));
        }
        let Some(genre) = genre else {
            return Ok(as_it_is(None));
        };
        match crate::convert::with_genre(
            &self.tools.converter,
            &planned.path,
            &planned.format,
            genre,
            &self.tools.temp_folder,
        ) {
            Ok(temp) => Ok(as_it_is(temp)),
            Err(why) => {
                // The kind tag helps the watch file it; without it the file
                // still lands in the folder for its kind.
                eprintln!(
                    "gmm: sending {} without the kind tag: {why}",
                    planned.path.display()
                );
                Ok(as_it_is(None))
            }
        }
    }

    /// A file that would be sent as it is but does not read as audio: a real
    /// song with a damaged tag or container reads again once ffmpeg has
    /// rewritten it without re-encoding. The result is checked the same way
    /// and sent from a temp file; anything else is never sent. Shown as
    /// converting while ffmpeg runs.
    fn repair(
        &self,
        planned: &PlannedFile,
        genre: Option<&str>,
        at: At,
    ) -> Result<TempFile, Failure> {
        if self.tools.converter.ffmpeg().is_none() {
            return Err(Failure::file(NOT_AUDIO));
        }
        self.set(at, Step::Converting, None);
        let extension = planned
            .path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let temp = TempFile::new(&self.tools.temp_folder, &extension)
            .map_err(|e| Failure::file(format!("cannot make a temp file to repair into: {e}")))?;
        let repaired = self
            .tools
            .converter
            .repair(&planned.path, &planned.format, genre, &temp)
            .map_err(|why| {
                eprintln!("gmm: cannot repair {}: {why}", planned.path.display());
            })
            .is_ok()
            && crate::library::tags::reads_as_audio(temp.path(), &planned.format);
        if repaired {
            Ok(temp)
        } else {
            Err(Failure::file(DAMAGED))
        }
    }

    /// Keeps how a send ended. A state file that cannot be written does not
    /// stop the copy: the file on the watch still matches by its tags.
    fn note(&self, watch_path: &str, end: SendEnd) {
        if let Err(error) = self.store.end_send(watch_path, end) {
            eprintln!("gmm: cannot keep the copy record: {error}");
        }
    }

    /// The folder for `kind` and `folders` below it, made where missing.
    /// Names that differ only in case are the same folder, as on the watch.
    fn folder(&mut self, kind: Kind, folders: &[String]) -> Result<(Handle, String), WatchError> {
        let mut handle = Handle::TOP;
        let mut path = String::new();
        let names = std::iter::once(kind_folder(kind).to_string())
            .chain(folders.iter().map(|f| safe_folder_name(f)));
        for name in names {
            let wanted = if path.is_empty() {
                name
            } else {
                format!("{path}/{name}")
            };
            let key = wanted.to_lowercase();
            if let Some((known, real)) = self.folders.get(&key) {
                (handle, path) = (*known, real.clone());
                continue;
            }
            let leaf = wanted.rsplit('/').next().unwrap_or(&wanted).to_string();
            let listed = self.session.list(handle, &self.stop)?;
            let found = listed
                .into_iter()
                .find(|o| o.is_folder && o.name.to_lowercase() == leaf.to_lowercase());
            let (next, real_leaf) = match found {
                Some(object) => (object.handle, object.name),
                None => (self.session.create_folder(handle, &leaf, &self.stop)?, leaf),
            };
            let real = if path.is_empty() {
                real_leaf
            } else {
                format!("{path}/{real_leaf}")
            };
            self.folders.insert(key, (next, real.clone()));
            (handle, path) = (next, real);
        }
        Ok((handle, path))
    }
}

/// What a file's send reads from: the library file, or a temp file made
/// from it, which is removed when this is dropped.
struct Prepared {
    /// The file name it gets on the watch, before it is made safe.
    name: String,
    library_file: PathBuf,
    temp: Option<TempFile>,
}

impl Prepared {
    fn path(&self) -> &std::path::Path {
        self.temp
            .as_ref()
            .map_or(self.library_file.as_path(), TempFile::path)
    }
}

/// The longest name the copy gives a file or folder on the watch, in
/// characters (all ASCII).
const NAME_LIMIT: usize = 100;

/// Characters kept in names besides ASCII letters and digits. Until the probe
/// says what the watch takes, the copy keeps to these.
const KEPT: &[char] = &[' ', '-', '_', '.', '(', ')', '&', '\'', ','];

/// `raw` with every character the watch may not take replaced by `_`, runs
/// of `_` or of spaces made one, no space or dot at either end, and at most
/// `limit` characters. Never empty.
fn safe(raw: &str, limit: usize) -> String {
    let mut name = String::new();
    for c in raw.chars() {
        let c = if c.is_ascii_alphanumeric() || KEPT.contains(&c) {
            c
        } else {
            '_'
        };
        if (c == '_' || c == ' ') && name.ends_with(c) {
            continue;
        }
        name.push(c);
    }
    let trim = |name: &str| name.trim_matches([' ', '.']).to_string();
    let mut name = trim(&name);
    if name.len() > limit {
        name = trim(&name[..limit]);
    }
    if name.is_empty() {
        "_".to_string()
    } else {
        name
    }
}

/// A folder name made safe for the watch.
fn safe_folder_name(raw: &str) -> String {
    safe(raw, NAME_LIMIT)
}

/// A file name made safe for the watch, keeping its extension (in lower
/// case) within the length limit.
fn safe_file_name(raw: &str) -> String {
    let (stem, extension) = split_extension(raw);
    if extension.is_empty() {
        return safe(stem, NAME_LIMIT);
    }
    let extension = safe(&extension.to_ascii_lowercase(), 10);
    format!(
        "{}.{extension}",
        safe(stem, NAME_LIMIT - 1 - extension.len())
    )
}

/// `wanted`, or else the first of `stem-2.ext`, `stem-3.ext`, ... that is not
/// `taken`, within the length limit.
fn free_name(wanted: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(wanted) {
        return wanted.to_string();
    }
    let (stem, extension) = split_extension(wanted);
    let extension = if extension.is_empty() {
        String::new()
    } else {
        format!(".{extension}")
    };
    (2u32..)
        .map(|n| {
            let suffix = format!("-{n}{extension}");
            let room = NAME_LIMIT.saturating_sub(suffix.len()).min(stem.len());
            format!("{}{suffix}", stem[..room].trim_end_matches([' ', '.']))
        })
        .find(|candidate| !taken(candidate))
        .expect("some number is free")
}

/// `name` as stem and extension; the extension is empty when there is none.
fn split_extension(name: &str) -> (&str, &str) {
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.trim().is_empty() && !extension.is_empty() => {
            (stem, extension)
        }
        _ => (name, ""),
    }
}

/// Why a file failed, and the watch's error when the run cannot go on.
struct Failure {
    why: String,
    breaks: Option<WatchError>,
}

impl Failure {
    /// This file failed; the run goes on.
    fn file(why: impl Into<String>) -> Failure {
        Failure {
            why: why.into(),
            breaks: None,
        }
    }
}

impl From<WatchError> for Failure {
    fn from(error: WatchError) -> Failure {
        Failure {
            why: reason(&error),
            breaks: breaks(&error).then_some(error),
        }
    }
}

/// Whether after `error` no other file can be copied either.
fn breaks(error: &WatchError) -> bool {
    !matches!(error, WatchError::Refused(_))
}

/// The watch's folder for each kind.
fn kind_folder(kind: Kind) -> &'static str {
    match kind {
        Kind::Music => "Music",
        Kind::Podcast => "Podcasts",
        Kind::Audiobook => "Audiobooks",
    }
}

/// Why a file failed, in words for the UI.
fn reason(error: &WatchError) -> String {
    match error {
        WatchError::NoWatch | WatchError::Unplugged => "the watch was unplugged".to_string(),
        WatchError::NotAnswering => "the watch stopped answering".to_string(),
        WatchError::NotOffering => "the watch is not offering its music storage".to_string(),
        WatchError::HeldElsewhere => "another program holds the watch".to_string(),
        WatchError::Stopped => "stopped".to_string(),
        WatchError::Refused(why) => format!("the watch refused: {why}"),
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// The report at the start of a run of `plan`.
fn start(report: &mut Report, plan: &Plan) {
    *report = Report {
        state: RunState::Running,
        items: plan
            .items
            .iter()
            .map(|item| ItemReport {
                id: item.id.clone(),
                kind: item.kind,
                name: item.name.clone(),
                step: Step::Waiting,
                why: None,
                files: item
                    .files
                    .iter()
                    .map(|f| FileReport {
                        id: f.id.clone(),
                        title: f.title.clone(),
                        size: f.size,
                        step: match f.action {
                            Action::Copy | Action::Convert => Step::Waiting,
                            Action::AlreadyOnWatch => Step::AlreadyOnWatch,
                            Action::NeedsConverting => Step::NeedsConverting,
                        },
                        watch_path: None,
                        why: (f.action == Action::NeedsConverting).then(|| NO_FFMPEG.to_string()),
                    })
                    .collect(),
            })
            .collect(),
        totals: Totals {
            files: plan.files,
            files_done: 0,
            // The files' own sizes, which the sends count up to.
            bytes: plan
                .items
                .iter()
                .flat_map(|i| &i.files)
                .filter(|f| matches!(f.action, Action::Copy | Action::Convert))
                .map(|f| f.size)
                .sum(),
            bytes_done: 0,
        },
        ..Report::default()
    };
    settle(report);
}

/// Whether a file is one the run copies (or tried to).
fn is_copied(step: Step) -> bool {
    !matches!(step, Step::AlreadyOnWatch | Step::NeedsConverting)
}

/// An item's step, from its files' steps.
fn item_step(files: &[FileReport]) -> Step {
    let has = |step: Step| files.iter().any(|f| f.step == step);
    let copied: Vec<Step> = files
        .iter()
        .map(|f| f.step)
        .filter(|s| is_copied(*s))
        .collect();
    if copied.is_empty() {
        return if has(Step::NeedsConverting) {
            Step::NeedsConverting
        } else {
            Step::AlreadyOnWatch
        };
    }
    let all = |step: Step| copied.iter().all(|s| *s == step);
    if has(Step::Converting) {
        Step::Converting
    } else if has(Step::Copying) {
        Step::Copying
    } else if has(Step::Checking) {
        Step::Checking
    } else if all(Step::Waiting) {
        Step::Waiting
    } else if has(Step::Waiting) {
        // Some files are done, the next is about to go.
        Step::Copying
    } else if has(Step::Failed) {
        Step::Failed
    } else if has(Step::NotCopied) {
        Step::NotCopied
    } else {
        Step::Done
    }
}

/// Brings the item steps, the counts and the line in line with the files.
fn settle(report: &mut Report) {
    for item in &mut report.items {
        item.step = item_step(&item.files);
        // The reason of its first file in the same step: why it failed,
        // or why it was not copied.
        item.why = item
            .files
            .iter()
            .filter(|f| f.step == item.step)
            .find_map(|f| f.why.clone());
    }
    let with_copies = report
        .items
        .iter()
        .filter(|i| i.files.iter().any(|f| is_copied(f.step)));
    report.of = with_copies.clone().count();
    report.copied = with_copies.filter(|i| i.step == Step::Done).count();
    let any_done = report
        .items
        .iter()
        .any(|i| i.files.iter().any(|f| f.step == Step::Done));
    report.unplug = any_done.then(|| UNPLUG.to_string());
    report.line = line(report);
}

/// `7 of 9 copied.`, with what was skipped and why.
fn line(report: &Report) -> String {
    let count = |step: Step| report.items.iter().filter(|i| i.step == step).count();
    let already = count(Step::AlreadyOnWatch);
    let converting = report
        .items
        .iter()
        .flat_map(|i| &i.files)
        .filter(|f| f.step == Step::NeedsConverting)
        .count();
    if report.state == RunState::Running {
        return format!("Copying: {} of {} copied.", report.copied, report.of);
    }
    if report.of == 0 && converting == 0 && already > 0 {
        return "Nothing copied: everything picked is already on the watch.".to_string();
    }
    let mut line = if report.of == 0 {
        "Nothing copied.".to_string()
    } else {
        format!("{} of {} copied.", report.copied, report.of)
    };
    if already > 0 {
        line.push_str(&format!(" {already} already on the watch."));
    }
    if converting > 0 {
        let files = if converting == 1 {
            "file needs converting and was"
        } else {
            "files need converting and were"
        };
        line.push_str(&format!(
            " {converting} {files} not copied: ffmpeg was not found."
        ));
    }
    line
}

fn refuse(report: &mut Report, why: String) {
    report.state = RunState::Refused;
    report.line = why.clone();
    report.reason = Some(why);
}
