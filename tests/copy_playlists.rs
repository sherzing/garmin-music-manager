//! Tests at the Copy seam for playlists (spec PC1 to PC8, PN1, PV4): a
//! picked playlist brings its tracks and then its list onto the watch. Each
//! test builds the filter library (see `common::filter_library`) with a
//! playlist folder `Playlists` in a temp folder and copies onto a simulated
//! watch.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::watch::{WatchUnderTest, simulated_with_capacity};
use garmin_music_manager::config::LibraryConfig;
use garmin_music_manager::copy::{self, ListAction, ListStep, Plan, Progress, Report, Tools};
use garmin_music_manager::library::{self, Library};
use garmin_music_manager::store::Store;
use garmin_music_manager::watch::{ListCheck, Stop};

/// The filter library with a playlist folder in a temp folder, its scan,
/// the state store, a simulated watch and the tools.
struct Setup {
    dir: tempfile::TempDir,
    config: LibraryConfig,
    library: Library,
    store: Arc<Store>,
    watch: WatchUnderTest,
    _temp: tempfile::TempDir,
    tools: Tools,
}

/// Album "First Light" (`Music/Band/First Light/1.mp3` "Morning Song",
/// `2.mp3` "Evening Song"), the loose track `Music/rain.mp3` "Rain Song",
/// album "Second Album" (`Music/Other/Second Album/a.mp3` "Second Song"),
/// the show's `Podcasts/Show/ep.mp3`, the track outside the library
/// `Elsewhere/far.mp3` "Far Song" by Far Band on album "Away", and the
/// empty playlist folder `Playlists`; then what `more` adds.
fn setup_with(more: impl FnOnce(&Path)) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    common::filter_library(dir.path());
    let share = dir.path().join("share");
    let second = common::put(&share, "Music/Other/Second Album/a.mp3", "untagged.mp3");
    common::set_tags(&second, "Second Song", "Other Band", "Second Album");
    let far = common::put(&share, "Elsewhere/far.mp3", "untagged.mp3");
    common::set_tags(&far, "Far Song", "Far Band", "Away");
    std::fs::create_dir_all(share.join("Playlists")).unwrap();
    more(&share);
    let config = LibraryConfig {
        music: vec![share.join("Music")],
        podcasts: vec![share.join("Podcasts")],
        audiobooks: vec![share.join("Books")],
        playlists: vec![share.join("Playlists")],
    };
    let library = library::scan(&config, None);
    let store = Store::open(&config, None);
    let temp = tempfile::tempdir().unwrap();
    let tools = Tools {
        converter: common::ffmpeg(),
        temp_folder: temp.path().to_path_buf(),
        list_check: ListCheck {
            pause: Duration::ZERO,
            limit: Duration::from_secs(20),
            as_sent_after: 6,
        },
    };
    Setup {
        dir,
        config,
        library,
        store,
        watch: simulated_with_capacity(10_000_000),
        _temp: temp,
        tools,
    }
}

/// Writes the playlist `name` into the playlist folder of `share`, one
/// line per entry, paths relative to the playlist folder.
fn list(share: &Path, name: &str, entries: &[&str]) {
    let text: String = entries.iter().map(|e| format!("{e}\n")).collect();
    common::put_text(share, &format!("Playlists/{name}"), &text);
}

const RAIN: &str = "../Music/rain.mp3";
const MORNING: &str = "../Music/Band/First Light/1.mp3";
const EVENING: &str = "../Music/Band/First Light/2.mp3";
const SECOND: &str = "../Music/Other/Second Album/a.mp3";
const FAR: &str = "../Elsewhere/far.mp3";
const EPISODE: &str = "../Podcasts/Show/ep.mp3";
const MISSING: &str = "../Music/missing.mp3";

const ROAD_TRIP: &str = "playlist:Road Trip.m3u8";

/// Where the copy puts each of those tracks on the watch.
const RAIN_ON_WATCH: &str = "Music/Other Band/Second Wind/rain.mp3";
const MORNING_ON_WATCH: &str = "Music/Fixture Band/First Light/1.mp3";
const EVENING_ON_WATCH: &str = "Music/Fixture Band/First Light/2.mp3";
const SECOND_ON_WATCH: &str = "Music/Other Band/Second Album/a.mp3";
const FAR_ON_WATCH: &str = "Music/Far Band/Away/far.mp3";

impl Setup {
    /// The share the library is in.
    fn share(&self) -> std::path::PathBuf {
        self.dir.path().join("share")
    }

    /// Scans the library again, as after a change to its files.
    fn rescan(&mut self) {
        self.library = library::scan(&self.config, None);
    }

    fn ids(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|s| s.to_string()).collect()
    }

    fn plan(&self, ids: &[&str]) -> Plan {
        let mut session = self.watch.open();
        let now = copy::look(session.as_mut(), &Stop::new()).unwrap();
        copy::plan(
            &self.library,
            &Self::ids(ids),
            &now,
            &self.store.kept(),
            &self.tools,
        )
        .unwrap()
    }

    fn copy(&self, ids: &[&str]) -> Report {
        self.copy_with(ids, &Progress::new())
    }

    fn copy_with(&self, ids: &[&str], progress: &Progress) -> Report {
        let mut session = self.watch.open();
        copy::run(
            &self.library,
            &Self::ids(ids),
            session.as_mut(),
            &self.store,
            &self.tools,
            progress,
        )
    }

    /// The audio files below the watch's music folder, sorted.
    fn audio_on_watch(&self) -> Vec<String> {
        let top = self.watch.sim().folder().to_path_buf();
        let mut found = Vec::new();
        let mut folders = vec![top.join("Music")];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if entry.file_type().unwrap().is_dir() {
                    folders.push(entry.path());
                } else if !name.ends_with(".m3u8") && !name.ends_with(".m3u") {
                    let rel = entry.path().strip_prefix(&top).unwrap().to_path_buf();
                    found.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        found.sort();
        found
    }

    /// The bytes of the file at `rel` on the watch, if there is one.
    fn watch_bytes(&self, rel: &str) -> Option<Vec<u8>> {
        std::fs::read(self.watch.sim().folder().join(rel)).ok()
    }

    /// The lines of the list at `rel` on the watch, as they are now.
    fn list_lines(&self, rel: &str) -> Vec<String> {
        let bytes = self
            .watch_bytes(rel)
            .unwrap_or_else(|| panic!("no list at {rel}"));
        String::from_utf8(bytes)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

/// `paths` in the watch's own form of a list: `0:/` and the path in
/// capitals.
fn watch_form(paths: &[&str]) -> Vec<String> {
    paths
        .iter()
        .map(|p| format!("0:/{}", p.to_uppercase()))
        .collect()
}

#[test]
fn a_picked_playlist_plans_its_tracks_and_one_step_of_space_for_its_list() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING, SECOND, MORNING]));

    let plan = s.plan(&[ROAD_TRIP]);

    assert_eq!(plan.files, 4);
    // Four tracks of under 32 KiB and the list: one step each.
    assert_eq!(plan.bytes, 5 * 32_768);
    assert!(plan.fits);
    assert_eq!(plan.items.len(), 1);
    assert_eq!(plan.items[0].id, ROAD_TRIP);
    assert_eq!(plan.items[0].name, "Road Trip");
    let titles: Vec<&str> = plan.items[0]
        .files
        .iter()
        .map(|f| f.title.as_str())
        .collect();
    assert_eq!(
        titles,
        ["Rain Song", "Evening Song", "Second Song", "Morning Song"]
    );
    assert_eq!(plan.playlists.len(), 1);
    let playlist = &plan.playlists[0];
    assert_eq!(playlist.id, ROAD_TRIP);
    assert_eq!(playlist.name, "Road Trip");
    assert_eq!(playlist.watch_path, "Music/Road Trip.m3u8");
    assert_eq!(
        (playlist.tracks, playlist.on_watch, playlist.to_copy),
        (4, 0, 4)
    );
    assert_eq!(playlist.list, ListAction::Write);
    assert_eq!(playlist.warning, None);
    let _ = &s.dir;
}

#[test]
fn the_tracks_land_in_their_own_folders_and_the_list_names_them_in_order_with_repeats() {
    let s = setup_with(|share| {
        list(
            share,
            "Road Trip.m3u8",
            &[RAIN, EVENING, SECOND, FAR, RAIN, EVENING],
        )
    });

    let report = s.copy(&[ROAD_TRIP]);

    assert_eq!(report.state, copy::RunState::Done);
    assert_eq!(
        s.audio_on_watch(),
        [
            FAR_ON_WATCH,
            EVENING_ON_WATCH,
            SECOND_ON_WATCH,
            RAIN_ON_WATCH
        ]
    );
    // The watch's own form, after its rewrite: what was sent, line for line.
    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&[
            RAIN_ON_WATCH,
            EVENING_ON_WATCH,
            SECOND_ON_WATCH,
            FAR_ON_WATCH,
            RAIN_ON_WATCH,
            EVENING_ON_WATCH
        ])
    );
    assert_eq!(report.playlists.len(), 1);
    let playlist = &report.playlists[0];
    assert_eq!(playlist.list, ListStep::Written);
    assert_eq!(playlist.watch_path, "Music/Road Trip.m3u8");
    assert_eq!(
        playlist.line,
        "6 of 6 tracks. The playlist is on the watch."
    );
    assert_eq!(report.line, "1 of 1 copied. 1 playlist written.");
    assert!(report.unplug.is_some());
    let kept = s.store.kept();
    let lists: Vec<(&str, &str)> = kept
        .lists()
        .iter()
        .map(|l| (l.watch_path.as_str(), l.playlist_id.as_str()))
        .collect();
    assert_eq!(lists, [("Music/Road Trip.m3u8", ROAD_TRIP)]);
}

#[test]
fn entries_not_found_and_left_out_are_named_and_kept_out_of_the_list() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, MISSING, EPISODE, EVENING]));

    let plan = s.plan(&[ROAD_TRIP]);
    let report = s.copy(&[ROAD_TRIP]);

    let planned = &plan.playlists[0];
    assert_eq!(
        (planned.entries, planned.tracks, planned.to_copy),
        (4, 2, 2)
    );
    assert_eq!(planned.not_found, [MISSING]);
    assert_eq!(planned.left_out, [EPISODE]);
    assert_eq!(
        planned.line,
        "2 tracks: 2 to copy, 0 on the watch; 1 not found; 1 left out (not music). \
         The playlist will be written."
    );
    let playlist = &report.playlists[0];
    assert_eq!(playlist.not_found, [MISSING]);
    assert_eq!(playlist.left_out, [EPISODE]);
    assert_eq!(
        playlist.line,
        "2 of 4 tracks; 1 not found; 1 left out (not music). The playlist is on the watch."
    );
    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&[RAIN_ON_WATCH, EVENING_ON_WATCH])
    );
    assert_eq!(s.audio_on_watch(), [EVENING_ON_WATCH, RAIN_ON_WATCH]);
}

#[test]
fn a_track_that_needs_converting_is_converted_and_the_list_names_the_converted_file() {
    let s = setup_with(|share| {
        common::put(share, "Music/Converted/1.ogg", "tagged.ogg");
        list(share, "Road Trip.m3u8", &[RAIN, "../Music/Converted/1.ogg"]);
    });

    let plan = s.plan(&[ROAD_TRIP]);
    let report = s.copy(&[ROAD_TRIP]);

    assert_eq!(plan.converting, 1);
    assert_eq!(report.playlists[0].list, ListStep::Written);
    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&[RAIN_ON_WATCH, "Music/Fixture Band/Converted/1.mp3"])
    );
}

#[test]
fn a_track_already_on_the_watch_is_not_copied_and_the_list_names_the_file_there() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[EVENING, RAIN]));
    // Another tool put Evening Song there, in a folder of its own.
    s.watch
        .put_foreign_fixture("Music/Elsewhere/evening song.mp3", "evening.mp3");

    let plan = s.plan(&[ROAD_TRIP]);
    let report = s.copy(&[ROAD_TRIP]);

    let planned = &plan.playlists[0];
    assert_eq!(
        (planned.tracks, planned.on_watch, planned.to_copy),
        (2, 1, 1)
    );
    assert_eq!(plan.files, 1);
    assert_eq!(report.line, "1 of 1 copied. 1 playlist written.");
    assert_eq!(
        s.audio_on_watch(),
        ["Music/Elsewhere/evening song.mp3", RAIN_ON_WATCH]
    );
    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&["Music/Elsewhere/evening song.mp3", RAIN_ON_WATCH])
    );
}

#[test]
fn the_same_playlist_copied_again_copies_nothing_writes_nothing_and_says_already_on_the_watch() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING, RAIN]));
    s.copy(&[ROAD_TRIP]);
    let list_before = s.watch_bytes("Music/Road Trip.m3u8").unwrap();

    let plan = s.plan(&[ROAD_TRIP]);
    let again = s.copy(&[ROAD_TRIP]);

    assert_eq!((plan.files, plan.lists, plan.bytes), (0, 0, 0));
    assert!(plan.items.is_empty());
    assert_eq!(plan.playlists[0].list, ListAction::AlreadyOnWatch);
    assert_eq!(
        plan.playlists[0].line,
        "3 tracks: 0 to copy, 3 on the watch. Already on the watch."
    );
    assert_eq!(again.playlists[0].list, ListStep::AlreadyOnWatch);
    assert_eq!(
        again.line,
        "Nothing copied: everything picked is already on the watch."
    );
    assert_eq!(again.unplug, None);
    assert_eq!(s.watch_bytes("Music/Road Trip.m3u8").unwrap(), list_before);
    assert_eq!(s.audio_on_watch(), [EVENING_ON_WATCH, RAIN_ON_WATCH]);
}

#[test]
fn a_changed_playlist_copies_its_new_track_and_replaces_the_list_this_tool_wrote() {
    let mut s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    s.copy(&[ROAD_TRIP]);
    list(&s.share(), "Road Trip.m3u8", &[SECOND, RAIN]);
    s.rescan();

    let plan = s.plan(&[ROAD_TRIP]);
    let report = s.copy(&[ROAD_TRIP]);

    assert_eq!(plan.playlists[0].list, ListAction::Replace);
    assert_eq!(
        plan.playlists[0].line,
        "2 tracks: 1 to copy, 1 on the watch. The playlist on the watch will be replaced."
    );
    assert_eq!(plan.files, 1);
    assert_eq!(report.playlists[0].list, ListStep::Written);
    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&[SECOND_ON_WATCH, RAIN_ON_WATCH])
    );
    // The track no longer in the playlist stays on the watch.
    assert_eq!(
        s.audio_on_watch(),
        [EVENING_ON_WATCH, SECOND_ON_WATCH, RAIN_ON_WATCH]
    );
    assert_eq!(s.store.kept().lists().len(), 1);
}

#[test]
fn a_track_that_fails_does_not_hold_the_list_back_and_retry_copies_it_and_writes_the_list_anew() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    s.watch.sim().drop_next_send();

    let report = s.copy(&[ROAD_TRIP]);

    let playlist = &report.playlists[0];
    assert_eq!(playlist.list, ListStep::Written);
    assert_eq!(playlist.failed, ["Rain Song"]);
    assert_eq!(
        playlist.line,
        "1 of 2 tracks; 1 not copied. The playlist is on the watch."
    );
    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&[EVENING_ON_WATCH])
    );
    assert_eq!(report.failed_ids(), [ROAD_TRIP]);

    let retried = s.copy(&["playlist:Road Trip.m3u8"]);

    assert_eq!(retried.playlists[0].list, ListStep::Written);
    assert_eq!(retried.playlists[0].failed, Vec::<String>::new());
    // The name the dropped send used is never used again.
    let rain_again = "Music/Other Band/Second Wind/rain-2.mp3";
    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&[rain_again, EVENING_ON_WATCH])
    );
    assert_eq!(retried.failed_ids(), Vec::<String>::new());
}

/// Waits until `progress` shows what `wanted` looks for (10 s at most).
fn wait_for(progress: &Progress, wanted: impl Fn(&Report) -> bool) -> Report {
    let start = std::time::Instant::now();
    loop {
        let report = progress.report();
        if wanted(&report) {
            return report;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "not reached within 10 s: {report:?}"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn after_cancel_no_list_is_written_and_the_result_says_so() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    s.watch.sim().hold_sends(true);
    let progress = Progress::new();

    let report = std::thread::scope(|scope| {
        let copying = scope.spawn(|| s.copy_with(&[ROAD_TRIP], &progress));
        wait_for(&progress, |r| {
            r.items
                .first()
                .is_some_and(|i| i.step == copy::Step::Copying)
        });
        progress.cancel();
        s.watch.sim().hold_sends(false);
        copying.join().unwrap()
    });

    assert_eq!(report.state, copy::RunState::Cancelled);
    let playlist = &report.playlists[0];
    assert_eq!(playlist.list, ListStep::NotWritten);
    assert_eq!(
        playlist.line,
        "0 of 2 tracks. The playlist was not written: the copy was cancelled before the playlist."
    );
    assert_eq!(report.line, "0 of 1 copied. 1 playlist not written.");
    assert_eq!(s.watch_bytes("Music/Road Trip.m3u8"), None);
    assert!(s.store.kept().lists().is_empty());
    assert_eq!(report.failed_ids(), Vec::<String>::new());
}

#[test]
fn unplugged_before_the_list_no_list_is_written_and_retry_writes_it() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    // Rain Song (1467 bytes) arrives; Evening Song is cut off.
    s.watch.sim().unplug_after_bytes(1467 + 100);

    let broken = s.copy(&[ROAD_TRIP]);

    assert_eq!(broken.state, copy::RunState::Stopped);
    assert_eq!(broken.playlists[0].list, ListStep::NotWritten);
    assert_eq!(
        broken.playlists[0].why.as_deref(),
        Some("the copy broke off before the playlist")
    );
    assert_eq!(s.watch_bytes("Music/Road Trip.m3u8"), None);
    assert_eq!(broken.failed_ids(), [ROAD_TRIP]);

    s.watch.sim().plug_in();
    let retried = s.copy(
        &broken
            .failed_ids()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );

    assert_eq!(retried.playlists[0].list, ListStep::Written);
    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&[RAIN_ON_WATCH, "Music/Fixture Band/First Light/2-2.mp3"])
    );
}

#[test]
fn a_track_the_watch_drops_from_the_list_is_named() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    s.copy(&["music:rain.mp3"]);
    s.watch.sim().hold_sends(true);
    let progress = Progress::new();

    let report = std::thread::scope(|scope| {
        let copying = scope.spawn(|| s.copy_with(&[ROAD_TRIP], &progress));
        wait_for(&progress, |r| {
            r.items
                .first()
                .is_some_and(|i| i.step == copy::Step::Copying)
        });
        // Rain Song goes from the watch while Evening Song is on its way:
        // the list still names it, and the watch drops that line.
        std::fs::remove_file(s.watch.sim().folder().join(RAIN_ON_WATCH)).unwrap();
        s.watch.sim().hold_sends(false);
        copying.join().unwrap()
    });

    let playlist = &report.playlists[0];
    assert_eq!(playlist.list, ListStep::Written);
    assert_eq!(playlist.dropped, ["Rain Song"]);
    assert_eq!(
        playlist.line,
        "1 of 2 tracks; 1 dropped by the watch. The playlist is on the watch."
    );
    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&[EVENING_ON_WATCH])
    );
}

#[test]
fn a_list_that_cannot_be_read_back_within_the_limit_is_written_but_not_checked() {
    let mut s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    s.tools.list_check.limit = Duration::ZERO;
    s.watch.sim().refuse_to_read_lists(true);

    let report = s.copy(&[ROAD_TRIP]);

    let playlist = &report.playlists[0];
    assert_eq!(playlist.list, ListStep::NotChecked);
    assert_eq!(
        playlist.line,
        "2 of 2 tracks. The playlist was written, but it could not be checked."
    );
    assert_eq!(report.line, "1 of 1 copied. 1 playlist written.");
    // As sent: one line per track, its path from the top, LF after each.
    assert_eq!(
        s.watch_bytes("Music/Road Trip.m3u8").unwrap(),
        format!("{RAIN_ON_WATCH}\n{EVENING_ON_WATCH}\n").into_bytes()
    );
    assert!(s.store.kept().wrote_list("Music/Road Trip.m3u8"));
}

#[test]
fn a_read_that_breaks_off_while_the_watch_rewrites_the_list_is_read_again() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    s.watch.sim().break_off_a_read_during_the_rewrite();

    let report = s.copy(&[ROAD_TRIP]);

    assert_eq!(report.playlists[0].list, ListStep::Written);
    assert_eq!(report.playlists[0].dropped, Vec::<String>::new());
}

#[test]
fn a_list_of_the_same_name_this_tool_did_not_write_is_left_alone_and_the_playlist_left_out() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    let foreign = b"0:/MUSIC/SOMEONE/ELSE.MP3\r\n";
    s.watch.put_foreign("Music/ROAD TRIP.m3u", foreign);

    let plan = s.plan(&[ROAD_TRIP]);
    let report = s.copy(&[ROAD_TRIP]);

    assert_eq!(plan.playlists[0].list, ListAction::LeftOut);
    let why = "Left out: a playlist named Road Trip is on the watch and was not put there \
               by this tool, so it is left as it is.";
    assert_eq!(plan.playlists[0].why.as_deref(), Some(why));
    assert_eq!(plan.playlists[0].line, why);
    assert!(plan.items.is_empty());
    assert_eq!((plan.files, plan.lists, plan.bytes), (0, 0, 0));
    assert_eq!(report.playlists[0].list, ListStep::LeftOut);
    assert_eq!(report.playlists[0].line, why);
    assert_eq!(report.line, "Nothing copied. 1 playlist left out.");
    assert_eq!(s.watch_bytes("Music/ROAD TRIP.m3u").unwrap(), foreign);
    assert_eq!(s.watch_bytes("Music/Road Trip.m3u8"), None);
    assert!(s.audio_on_watch().is_empty());
}

#[test]
fn a_foreign_list_with_exactly_the_playlists_tracks_counts_as_on_the_watch_and_a_change_replaces_it()
 {
    let mut s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    s.copy(&["music:rain.mp3", "music:Band/First Light"]);
    let foreign = format!(
        "0:/{}\r\n0:/{}\r\n",
        RAIN_ON_WATCH.to_uppercase(),
        EVENING_ON_WATCH.to_uppercase()
    );
    s.watch
        .put_foreign("Music/Road Trip.m3u", foreign.as_bytes());

    let plan = s.plan(&[ROAD_TRIP]);
    let report = s.copy(&[ROAD_TRIP]);

    assert_eq!(plan.playlists[0].list, ListAction::AlreadyOnWatch);
    assert_eq!(plan.playlists[0].watch_path, "Music/Road Trip.m3u");
    assert_eq!(report.playlists[0].list, ListStep::AlreadyOnWatch);
    assert_eq!(
        s.watch_bytes("Music/Road Trip.m3u").unwrap(),
        foreign.as_bytes()
    );
    assert!(s.store.kept().wrote_list("Music/Road Trip.m3u"));

    list(&s.share(), "Road Trip.m3u8", &[EVENING, RAIN]);
    s.rescan();
    let changed = s.copy(&[ROAD_TRIP]);

    assert_eq!(changed.playlists[0].list, ListStep::Written);
    assert_eq!(s.watch_bytes("Music/Road Trip.m3u"), None);
    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&[EVENING_ON_WATCH, RAIN_ON_WATCH])
    );
}

#[test]
fn the_list_gets_the_playlists_name_made_safe_and_a_second_playlist_with_that_name_is_left_out() {
    let s = setup_with(|share| {
        list(share, "Mix: One.m3u8", &[RAIN]);
        list(share, "Mix? One.m3u", &[EVENING]);
    });

    let plan = s.plan(&["playlist:Mix: One.m3u8", "playlist:Mix? One.m3u"]);
    let report = s.copy(&["playlist:Mix: One.m3u8", "playlist:Mix? One.m3u"]);

    assert_eq!(plan.playlists[0].watch_path, "Music/Mix_ One.m3u8");
    assert_eq!(plan.playlists[0].list, ListAction::Write);
    assert_eq!(plan.playlists[1].list, ListAction::LeftOut);
    assert_eq!(
        plan.playlists[1].why.as_deref(),
        Some(
            "Left out: the playlist Mix: One has the same name on the watch, \
             and only one of them can be there."
        )
    );
    assert_eq!(plan.files, 1);
    assert_eq!(
        report.line,
        "1 of 1 copied. 1 playlist written. 1 playlist left out."
    );
    assert_eq!(
        s.list_lines("Music/Mix_ One.m3u8"),
        watch_form(&[RAIN_ON_WATCH])
    );
    assert_eq!(s.audio_on_watch(), [RAIN_ON_WATCH]);
}

#[test]
fn a_playlist_of_more_than_200_tracks_gets_a_warning_and_can_still_be_copied() {
    let s = setup_with(|share| {
        list(share, "Long.m3u8", &[RAIN; 201]);
        list(share, "Two hundred.m3u8", &[RAIN; 200]);
    });

    let plan = s.plan(&["playlist:Long.m3u8", "playlist:Two hundred.m3u8"]);
    let report = s.copy(&["playlist:Long.m3u8"]);

    let warning = "This playlist has 201 tracks. Some watches are reported to freeze with \
                   more than 200 in one playlist.";
    assert_eq!(plan.playlists[0].warning.as_deref(), Some(warning));
    assert_eq!(plan.playlists[0].list, ListAction::Write);
    assert_eq!(plan.playlists[1].warning, None);
    assert_eq!(report.playlists[0].warning.as_deref(), Some(warning));
    assert_eq!(report.playlists[0].list, ListStep::Written);
    assert_eq!(s.list_lines("Music/Long.m3u8").len(), 201);
}

#[test]
fn a_list_whose_send_was_under_way_at_a_restart_is_removed_and_written_again() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    // The program stopped during the send; the watch has since rewritten
    // what it got, so it is smaller than the list sent.
    s.store
        .begin_send(&garmin_music_manager::store::Sending {
            watch_path: "Music/Road Trip.m3u8".to_string(),
            library_id: Some(ROAD_TRIP.to_string()),
            size: Some(500),
            list: true,
        })
        .unwrap();
    s.watch
        .put_foreign("Music/Road Trip.m3u8", b"0:/MUSIC/A.MP3\r\n");

    copy::clean_up(s.watch.open().as_mut(), &s.store, &Stop::new()).unwrap();

    assert_eq!(s.watch_bytes("Music/Road Trip.m3u8"), None);
    assert_eq!(s.store.sending_now(), None);

    let report = s.copy(&[ROAD_TRIP]);

    assert_eq!(report.playlists[0].list, ListStep::Written);
    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&[RAIN_ON_WATCH, EVENING_ON_WATCH])
    );
}

#[test]
fn the_rule_for_half_sent_audio_never_removes_a_list() {
    let s = setup_with(|_| {});
    // A send under way noted without saying it was a list, at a list's
    // path, with a smaller file there: left alone.
    let state = s.share().join("Music/.garmin-music-manager/state.json");
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    std::fs::write(
        &state,
        r#"{ "version": 1, "sending": { "watch_path": "Music/Mine.m3u8",
             "library_id": "music:rain.mp3", "size": 500 } }"#,
    )
    .unwrap();
    s.watch
        .put_foreign("Music/Mine.m3u8", b"0:/MUSIC/A.MP3\r\n");

    copy::clean_up(s.watch.open().as_mut(), &s.store, &Stop::new()).unwrap();

    assert_eq!(
        s.watch_bytes("Music/Mine.m3u8").unwrap(),
        b"0:/MUSIC/A.MP3\r\n"
    );
    assert_eq!(s.store.sending_now(), None);
}

#[test]
fn a_state_file_from_before_playlists_still_loads_and_gets_the_record_of_lists() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN]));
    let state = s.share().join("Music/.garmin-music-manager/state.json");
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    std::fs::write(
        &state,
        r#"{ "version": 1, "listening": { "podcast:Show/ep.mp3": "started" },
             "copied": [ { "library_id": "music:Band/First Light/2.mp3",
                           "watch_path": "Music/Fixture Band/First Light/2.mp3",
                           "size": 1472, "copied_at": 1 } ],
             "deleted": [], "sending": null }"#,
    )
    .unwrap();

    let report = s.copy(&[ROAD_TRIP]);

    assert_eq!(report.playlists[0].list, ListStep::Written);
    let kept = s.store.kept();
    assert_eq!(kept.lists().len(), 1);
    assert_eq!(kept.copied().len(), 2);
    assert_eq!(
        kept.listening("podcast:Show/ep.mp3"),
        garmin_music_manager::store::Listening::Started
    );
}

#[test]
fn a_playlist_that_cannot_be_read_or_has_no_tracks_is_left_out_with_one_line() {
    use std::os::unix::fs::PermissionsExt;
    let s = setup_with(|share| {
        list(share, "Empty.m3u8", &[MISSING, EPISODE]);
        list(share, "Locked.m3u8", &[RAIN]);
        std::fs::set_permissions(
            share.join("Playlists/Locked.m3u8"),
            std::fs::Permissions::from_mode(0o000),
        )
        .unwrap();
    });
    let locked = s.share().join("Playlists/Locked.m3u8");
    let can_read_it = std::fs::read(&locked).is_ok();

    let plan = s.plan(&["playlist:Empty.m3u8", "playlist:Locked.m3u8"]);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();

    assert_eq!(plan.playlists[0].list, ListAction::LeftOut);
    assert_eq!(
        plan.playlists[0].why.as_deref(),
        Some("Left out: it has no tracks to copy.")
    );
    if can_read_it {
        // Running as a user who reads everything (root): nothing to check.
        eprintln!("NOT RUN: this user can read a file with no read permission");
        return;
    }
    assert_eq!(plan.playlists[1].list, ListAction::LeftOut);
    assert_eq!(
        plan.playlists[1].why.as_deref(),
        Some("Left out: the playlist file could not be read.")
    );
    assert!(plan.items.is_empty());
}

#[test]
fn a_track_picked_twice_through_an_album_and_a_playlist_is_planned_once_and_the_fit_counts_the_list()
 {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[MORNING, RAIN, MORNING]));

    let plan = s.plan(&["music:Band/First Light", ROAD_TRIP]);

    let files: Vec<(&str, Vec<&str>)> = plan
        .items
        .iter()
        .map(|i| {
            (
                i.id.as_str(),
                i.files.iter().map(|f| f.title.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        files,
        [
            (
                "music:Band/First Light",
                vec!["Morning Song", "Evening Song"]
            ),
            (ROAD_TRIP, vec!["Rain Song"]),
        ]
    );
    assert_eq!(
        (plan.playlists[0].tracks, plan.playlists[0].to_copy),
        (3, 3)
    );
    // Three tracks and the list, one step each.
    assert_eq!(plan.bytes, 4 * 32_768);

    let report = s.copy(&["music:Band/First Light", ROAD_TRIP]);

    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&[MORNING_ON_WATCH, RAIN_ON_WATCH, MORNING_ON_WATCH])
    );
    assert_eq!(report.line, "2 of 2 copied. 1 playlist written.");
}

#[test]
fn a_list_of_its_name_that_cannot_be_read_now_is_taken_when_foreign_and_written_anew_when_its_own()
{
    let s = setup_with(|share| {
        list(share, "Road Trip.m3u8", &[RAIN]);
        list(share, "Other.m3u8", &[EVENING]);
    });
    s.copy(&[ROAD_TRIP]);
    s.watch
        .put_foreign("Music/Other.m3u8", b"0:/MUSIC/A.MP3\r\n");
    s.watch.sim().refuse_to_read_lists(true);

    let plan = s.plan(&[ROAD_TRIP, "playlist:Other.m3u8"]);

    assert_eq!(plan.playlists[0].list, ListAction::Replace);
    assert_eq!(plan.playlists[1].list, ListAction::LeftOut);
}

#[test]
fn a_track_the_watch_drops_is_named_even_when_its_rewrite_comes_late() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    s.copy(&["music:rain.mp3"]);
    // The first four reads give the list as sent, the fifth the watch's
    // form: as the real watch can take more than four seconds.
    s.watch.sim().put_off_list_rewrites(3);
    s.watch.sim().hold_sends(true);
    let progress = Progress::new();

    let report = std::thread::scope(|scope| {
        let copying = scope.spawn(|| s.copy_with(&[ROAD_TRIP], &progress));
        wait_for(&progress, |r| {
            r.items
                .first()
                .is_some_and(|i| i.step == copy::Step::Copying)
        });
        std::fs::remove_file(s.watch.sim().folder().join(RAIN_ON_WATCH)).unwrap();
        s.watch.sim().hold_sends(false);
        copying.join().unwrap()
    });

    let playlist = &report.playlists[0];
    assert_eq!(playlist.list, ListStep::Written);
    assert_eq!(playlist.dropped, ["Rain Song"]);
    assert_eq!(
        s.list_lines("Music/Road Trip.m3u8"),
        watch_form(&[EVENING_ON_WATCH])
    );
}

#[test]
fn a_watch_that_does_not_rewrite_the_list_ends_as_written_after_the_given_number_of_readings() {
    let mut s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    // Put off beyond any number of readings the check makes.
    s.watch.sim().put_off_list_rewrites(u32::MAX);
    // Readings without a pause: they settle long before this limit.
    s.tools.list_check.limit = Duration::from_secs(5);
    let started = std::time::Instant::now();

    let report = s.copy(&[ROAD_TRIP]);

    assert_eq!(report.playlists[0].list, ListStep::Written);
    assert_eq!(report.playlists[0].dropped, Vec::<String>::new());
    assert_eq!(
        s.watch_bytes("Music/Road Trip.m3u8").unwrap(),
        format!("{RAIN_ON_WATCH}\n{EVENING_ON_WATCH}\n").into_bytes()
    );
    assert!(started.elapsed() < Duration::from_secs(4), "it waited");
}

#[test]
fn a_send_under_way_noted_as_a_list_removes_nothing_but_a_list_directly_in_the_music_folder() {
    let s = setup_with(|_| {});
    s.watch.put_foreign_fixture(RAIN_ON_WATCH, "rain.mp3");
    s.watch
        .put_foreign("Music/Lists/Mine.m3u8", b"0:/MUSIC/A.MP3\r\n");
    let state = s.share().join("Music/.garmin-music-manager/state.json");
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    // A damaged state file says "list" for an audio file.
    let note = |path: &str| {
        format!(
            r#"{{ "version": 1, "sending": {{ "watch_path": "{path}",
                 "library_id": "playlist:Mine.m3u8", "size": 500, "list": true }} }}"#
        )
    };

    std::fs::write(&state, note(RAIN_ON_WATCH)).unwrap();
    copy::clean_up(s.watch.open().as_mut(), &s.store, &Stop::new()).unwrap();

    assert_eq!(
        s.watch_bytes(RAIN_ON_WATCH).unwrap(),
        std::fs::read(common::fixture("rain.mp3")).unwrap()
    );
    assert_eq!(s.store.sending_now(), None);

    std::fs::write(&state, note("Music/Lists/Mine.m3u8")).unwrap();
    copy::clean_up(s.watch.open().as_mut(), &s.store, &Stop::new()).unwrap();

    assert_eq!(
        s.watch_bytes("Music/Lists/Mine.m3u8").unwrap(),
        b"0:/MUSIC/A.MP3\r\n"
    );
    assert_eq!(s.store.sending_now(), None);
}

#[test]
fn the_reports_line_names_tracks_after_the_total_one_track_or_more() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN]));

    let report = s.copy(&[ROAD_TRIP]);

    assert_eq!(
        report.playlists[0].line,
        "1 of 1 track. The playlist is on the watch."
    );
}
