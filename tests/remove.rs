//! Tests at the Remove seam (spec slice 03, RM1 to RM3, RP1, RP2, RP4, RR1
//! to RR8): picks, the watch as seen and the state file in; plan and result
//! out. Each test builds the filter library (see `common::filter_library`)
//! in a temp folder, copies onto a simulated watch what it needs there, and
//! then removes.

mod common;

use std::sync::Arc;

use common::watch::{Hooked, WatchUnderTest, simulated_with_capacity};
use garmin_music_manager::config::LibraryConfig;
use garmin_music_manager::copy::{self, RunState, Tools};
use garmin_music_manager::library::{self, Library};
use garmin_music_manager::remove::{self, Picks, Plan, Progress, Report};
use garmin_music_manager::store::Store;
use garmin_music_manager::watch::{Session, Stop};

/// The filter library in a temp folder, its scan, the state store next to
/// it, a simulated watch, and the copy's tools.
struct Setup {
    dir: tempfile::TempDir,
    config: LibraryConfig,
    library: Library,
    store: Arc<Store>,
    watch: WatchUnderTest,
    _temp: tempfile::TempDir,
    tools: Tools,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    common::filter_library(dir.path());
    let share = dir.path().join("share");
    let config = LibraryConfig {
        music: vec![share.join("Music")],
        podcasts: vec![share.join("Podcasts")],
        audiobooks: vec![share.join("Books")],
        ..Default::default()
    };
    let library = library::scan(&config, None);
    let store = Store::open(&config, None);
    let temp = tempfile::tempdir().unwrap();
    let tools = Tools {
        converter: common::ffmpeg(),
        temp_folder: temp.path().to_path_buf(),
        list_check: Default::default(),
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

const ALBUM: &str = "music:Band/First Light";
const RAIN: &str = "music:rain.mp3";
const EPISODE: &str = "podcast:Show/ep.mp3";

/// Where the copy puts those on the watch.
const MORNING_ON_WATCH: &str = "Music/Fixture Band/First Light/1.mp3";
const EVENING_ON_WATCH: &str = "Music/Fixture Band/First Light/2.mp3";
const RAIN_ON_WATCH: &str = "Music/Other Band/Second Wind/rain.mp3";
const EPISODE_ON_WATCH: &str = "Podcasts/Fixture Show/ep.mp3";

fn ids(ids: &[&str]) -> Picks {
    Picks {
        ids: ids.iter().map(|s| s.to_string()).collect(),
        watch_paths: Vec::new(),
        only_copies: false,
    }
}

impl Setup {
    /// Copies `ids` onto the watch; every file must arrive.
    fn copy(&self, ids: &[&str]) {
        let mut session = self.watch.open();
        let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        let report = copy::run(
            &self.library,
            &ids,
            session.as_mut(),
            &self.store,
            &self.tools,
            &copy::Progress::new(),
        );
        assert_eq!(report.state, RunState::Done, "{}", report.line);
    }

    fn plan(&self, picks: &Picks) -> Plan {
        self.try_plan(picks).unwrap()
    }

    fn try_plan(&self, picks: &Picks) -> Result<Plan, remove::PlanError> {
        let mut session = self.watch.open();
        let now = copy::look(session.as_mut(), &Stop::new()).unwrap();
        remove::plan(&self.library, picks, &now, &self.store.kept())
    }

    /// Plans `picks` and removes what the plan shows.
    fn remove(&self, picks: &Picks) -> Report {
        let key = self.plan(picks).key;
        self.remove_with_key(picks, &key)
    }

    fn remove_with_key(&self, picks: &Picks, key: &str) -> Report {
        let mut session = self.watch.open();
        self.remove_on(picks, key, session.as_mut(), &Progress::new())
    }

    fn remove_on(
        &self,
        picks: &Picks,
        key: &str,
        session: &mut dyn Session,
        progress: &Progress,
    ) -> Report {
        remove::run(
            &self.library,
            picks,
            key,
            session,
            &self.store,
            self.tools.list_check,
            progress,
        )
    }

    /// Plans `picks` and removes them through a session whose deletes and
    /// sends go past `hooked` first.
    fn remove_hooked(&self, picks: &Picks, hooked: impl FnOnce(Hooked) -> Hooked) -> Report {
        self.remove_hooked_with(picks, &Progress::new(), hooked)
    }

    fn remove_hooked_with(
        &self,
        picks: &Picks,
        progress: &Progress,
        hooked: impl FnOnce(Hooked) -> Hooked,
    ) -> Report {
        let key = self.plan(picks).key;
        let mut session = hooked(Hooked::new(self.watch.open()));
        self.remove_on(picks, &key, &mut session, progress)
    }

    /// The paths of the files below the watch's kind folders, sorted.
    fn on_watch(&self) -> Vec<String> {
        self.below_kind_folders(false)
    }

    /// The paths of the folders below the watch's kind folders, sorted.
    fn folders_on_watch(&self) -> Vec<String> {
        self.below_kind_folders(true)
    }

    fn below_kind_folders(&self, folders_only: bool) -> Vec<String> {
        let mut found = Vec::new();
        let top = self.watch.sim().folder().to_path_buf();
        let mut folders = vec![
            top.join("Music"),
            top.join("Podcasts"),
            top.join("Audiobooks"),
        ];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                let is_dir = entry.file_type().unwrap().is_dir();
                if is_dir {
                    folders.push(entry.path());
                }
                if is_dir == folders_only {
                    let rel = entry.path().strip_prefix(&top).unwrap().to_path_buf();
                    found.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
        found.sort();
        found
    }

    fn free(&self) -> u64 {
        self.watch.open().space(&Stop::new()).unwrap().free
    }
}

/// The items of a plan as (id, name, watch paths of their files).
fn items(plan: &Plan) -> Vec<(String, String, Vec<String>)> {
    plan.items
        .iter()
        .map(|i| {
            (
                i.id.clone(),
                i.name.clone(),
                i.files.iter().map(|f| f.watch_path.clone()).collect(),
            )
        })
        .collect()
}

#[test]
fn the_plan_names_each_item_with_its_files_on_the_watch_the_space_that_comes_free_and_the_free_space_after()
 {
    let s = setup();
    s.copy(&[ALBUM, EPISODE]);
    let free = s.free();

    let plan = s.plan(&ids(&[ALBUM, EPISODE]));

    assert_eq!(
        items(&plan),
        [
            (
                ALBUM.to_string(),
                "First Light".to_string(),
                vec![MORNING_ON_WATCH.to_string(), EVENING_ON_WATCH.to_string()]
            ),
            (
                EPISODE.to_string(),
                "Episode One".to_string(),
                vec![EPISODE_ON_WATCH.to_string()]
            ),
        ]
    );
    assert_eq!(plan.files, 3);
    // Three files of under 32 KiB: one step each.
    assert_eq!(plan.bytes, 3 * 32_768);
    assert_eq!(plan.free, free);
    assert_eq!(plan.free_after, free + 3 * 32_768);
    let _ = (&s.dir, &s.config);
}

#[test]
fn ticked_rows_that_are_not_on_the_watch_are_not_in_the_plan_and_a_partly_copied_album_plans_only_its_files_there()
 {
    let s = setup();
    s.copy(&["music:Band/First Light/1.mp3"]);

    let plan = s.plan(&ids(&[RAIN, ALBUM, EPISODE]));

    assert_eq!(
        items(&plan),
        [(
            ALBUM.to_string(),
            "First Light".to_string(),
            vec![MORNING_ON_WATCH.to_string()]
        )]
    );
    assert_eq!((plan.files, plan.bytes), (1, 32_768));
    assert_eq!(plan.message, "1 file to remove. 32.8 kB comes free.");

    let nothing = s.plan(&ids(&[RAIN, EPISODE]));

    assert!(nothing.items.is_empty());
    assert_eq!((nothing.files, nothing.bytes), (0, 0));
    assert_eq!(
        nothing.message,
        "Nothing to remove: nothing picked is on the watch."
    );
}

/// A file another tool put on the watch, not in the library.
const STRANGER_ON_WATCH: &str = "Music/Stranger/stranger.mp3";

fn with_paths(picks: Picks, paths: &[&str], only_copies: bool) -> Picks {
    Picks {
        watch_paths: paths.iter().map(|s| s.to_string()).collect(),
        only_copies,
        ..picks
    }
}

#[test]
fn a_file_not_in_the_library_is_listed_apart_as_the_only_copy_and_goes_only_with_that_tick() {
    let s = setup();
    s.copy(&[RAIN]);
    s.watch
        .put_foreign_fixture(STRANGER_ON_WATCH, "untagged.mp3");
    let free = s.free();

    let without = s.plan(&with_paths(ids(&[RAIN]), &[STRANGER_ON_WATCH], false));

    assert_eq!(
        items(&without),
        [(
            RAIN.to_string(),
            "Rain Song".to_string(),
            vec![RAIN_ON_WATCH.to_string()]
        )]
    );
    let only: Vec<(&str, &str)> = without
        .only_copies
        .items
        .iter()
        .flat_map(|i| {
            i.files
                .iter()
                .map(|f| (i.name.as_str(), f.watch_path.as_str()))
        })
        .collect();
    assert_eq!(only, [("stranger.mp3", STRANGER_ON_WATCH)]);
    assert!(!without.only_copies.go);
    assert_eq!((without.files, without.bytes), (1, 32_768));
    assert_eq!(without.free_after, free + 32_768);

    let with = s.plan(&with_paths(ids(&[RAIN]), &[STRANGER_ON_WATCH], true));

    assert!(with.only_copies.go);
    assert_eq!(with.only_copies.items, without.only_copies.items);
    assert_eq!((with.files, with.bytes), (2, 2 * 32_768));
    assert_eq!(with.free_after, free + 2 * 32_768);
}

#[test]
fn a_pick_that_names_anything_but_an_audio_file_or_a_list_in_the_music_folders_refuses_the_whole_plan()
 {
    let s = setup();
    s.copy(&[RAIN]);
    s.watch.put_foreign("Music/notes.txt", b"not audio");
    s.watch.put_foreign("GARMIN/Apps/app.mp3", b"not ours");

    for path in [
        "GARMIN/GarminDevice.xml",
        "GARMIN/Apps/app.mp3",
        "Music/notes.txt",
        "Music/Other Band",
        "Music",
        "Music/../GARMIN/GarminDevice.xml",
        "Music/Other Band/../../GARMIN/x.mp3",
        "Podcasts/list.m3u8",
        "",
    ] {
        let picked = with_paths(ids(&[RAIN]), &[RAIN_ON_WATCH, path], true);

        assert_eq!(
            s.try_plan(&picked),
            Err(remove::PlanError::NotRemovable(path.to_string())),
            "{path:?}"
        );
    }
    assert_eq!(
        s.try_plan(&ids(&[RAIN, "music:nothing.mp3"])),
        Err(remove::PlanError::Unknown("music:nothing.mp3".to_string()))
    );
    // An audio file in a music folder that is not on the watch (any more)
    // is only not in the plan.
    let gone = s.plan(&with_paths(
        ids(&[]),
        &["Music/gone.mp3", RAIN_ON_WATCH],
        true,
    ));
    assert_eq!(gone.files, 1);
}

#[test]
fn the_key_is_the_same_for_the_same_removal_and_differs_when_anything_removed_differs() {
    let s = setup();
    s.copy(&["music:Band/First Light/1.mp3", RAIN]);
    s.watch
        .put_foreign_fixture(STRANGER_ON_WATCH, "untagged.mp3");
    let key = |picks: &Picks| s.plan(picks).key;
    let picks = with_paths(ids(&[ALBUM, RAIN]), &[STRANGER_ON_WATCH], false);
    let first = key(&picks);

    assert!(!first.is_empty());
    assert_eq!(key(&picks), first);
    assert_eq!(
        key(&with_paths(
            ids(&[RAIN, ALBUM]),
            &[STRANGER_ON_WATCH],
            false
        )),
        first,
        "the order of the picks does not count"
    );
    // Something not removed changed on the watch: the same removal.
    s.watch
        .put_foreign_fixture("Music/Else/else.mp3", "untagged.mp3");
    assert_eq!(key(&picks), first);

    assert_ne!(key(&ids(&[ALBUM])), first, "other picks");
    assert_ne!(
        key(&with_paths(ids(&[ALBUM, RAIN]), &[STRANGER_ON_WATCH], true)),
        first,
        "the only-copy tick"
    );
    s.copy(&["music:Band/First Light/2.mp3"]);
    assert_ne!(key(&picks), first, "another file of a pick is on the watch");
}

/// The files of a report as (watch path, step).
fn steps(report: &Report) -> Vec<(String, remove::Step)> {
    report
        .items
        .iter()
        .flat_map(|i| &i.files)
        .map(|f| (f.watch_path.clone(), f.step))
        .collect()
}

#[test]
fn removing_takes_each_file_off_checks_it_by_listing_and_says_how_many_with_the_free_space_read_again()
 {
    let s = setup();
    s.copy(&[ALBUM, EPISODE, RAIN]);
    let free = s.free();

    let report = s.remove(&ids(&[ALBUM, EPISODE]));

    assert_eq!(report.state, RunState::Done);
    assert_eq!(s.on_watch(), [RAIN_ON_WATCH]);
    assert_eq!(
        steps(&report),
        [
            (MORNING_ON_WATCH.to_string(), remove::Step::Removed),
            (EVENING_ON_WATCH.to_string(), remove::Step::Removed),
            (EPISODE_ON_WATCH.to_string(), remove::Step::Removed),
        ]
    );
    assert!(report.items.iter().all(|i| i.step == remove::Step::Removed));
    let free_now = s.free();
    assert!(free_now > free);
    assert_eq!(report.free, Some(free_now));
    assert_eq!((report.totals.files, report.totals.removed), (3, 3));
    assert_eq!(
        report.line,
        format!("3 of 3 removed. {} free now.", copy::size_text(free_now))
    );
}

#[test]
fn when_the_watch_or_the_ticks_changed_since_the_plan_nothing_is_removed_and_it_says_look_again() {
    let s = setup();
    s.copy(&["music:Band/First Light/1.mp3", RAIN]);
    let key = s.plan(&ids(&[ALBUM])).key;
    s.copy(&["music:Band/First Light/2.mp3"]);

    let watch_changed = s.remove_with_key(&ids(&[ALBUM]), &key);
    let ticks_changed = s.remove_with_key(&ids(&[ALBUM, RAIN]), &key);

    for report in [watch_changed, ticks_changed] {
        assert_eq!(report.state, RunState::Refused);
        assert_eq!(report.line, "The watch changed. Look again.");
        assert!(report.items.is_empty());
    }
    assert_eq!(
        s.on_watch(),
        [MORNING_ON_WATCH, EVENING_ON_WATCH, RAIN_ON_WATCH]
    );
}

#[test]
fn a_removal_with_a_pick_outside_the_music_folders_removes_nothing_at_all() {
    let s = setup();
    s.copy(&[RAIN]);
    let picks = with_paths(ids(&[RAIN]), &["GARMIN/GarminDevice.xml"], true);

    let report = s.remove_with_key(&picks, "any key");

    assert_eq!(report.state, RunState::Refused);
    assert_eq!(
        report.line,
        "Only audio files and playlists in the watch's music folders can be removed, and \
         \"GARMIN/GarminDevice.xml\" is not one. Nothing was removed."
    );
    assert_eq!(s.on_watch(), [RAIN_ON_WATCH]);
    assert!(
        s.watch
            .sim()
            .folder()
            .join("GARMIN/GarminDevice.xml")
            .is_file()
    );
}

#[test]
fn a_folder_the_removal_left_empty_is_removed_up_to_but_not_including_music_podcasts_and_audiobooks()
 {
    let s = setup();
    s.copy(&[ALBUM, EPISODE, RAIN, "audiobook:Single.m4b"]);
    // Not audio: the removal does not see it, and its folder is not empty.
    s.watch
        .put_foreign("Music/Other Band/Second Wind/cover.jpg", b"a picture");

    let report = s.remove(&ids(&[ALBUM, EPISODE, RAIN, "audiobook:Single.m4b"]));

    assert_eq!(report.state, RunState::Done);
    assert_eq!(s.on_watch(), ["Music/Other Band/Second Wind/cover.jpg"]);
    assert_eq!(
        s.folders_on_watch(),
        ["Music/Other Band", "Music/Other Band/Second Wind"]
    );
    let mut folders = report.folders.clone();
    folders.sort();
    assert_eq!(
        folders,
        [
            "Audiobooks/Single",
            "Music/Fixture Band",
            "Music/Fixture Band/First Light",
            "Podcasts/Fixture Show",
        ]
    );
    for top in ["Music", "Podcasts", "Audiobooks"] {
        assert!(s.watch.sim().folder().join(top).is_dir(), "{top} is gone");
    }
}

use garmin_music_manager::watch::{Refusal, WatchError};

#[test]
fn a_file_the_watch_refuses_to_delete_is_named_with_the_reason_and_the_others_still_go() {
    let s = setup();
    s.copy(&[ALBUM, RAIN]);

    let report = s.remove_hooked(&ids(&[ALBUM, RAIN]), |session| {
        session.on_delete(|name| {
            (name == "1.mp3").then(|| WatchError::Refused(Refusal::Other("access denied".into())))
        })
    });

    assert_eq!(report.state, RunState::Done);
    assert_eq!(s.on_watch(), [MORNING_ON_WATCH]);
    let album = &report.items[0];
    assert_eq!(album.step, remove::Step::Refused);
    assert_eq!(album.files[0].step, remove::Step::Refused);
    assert_eq!(
        album.files[0].why.as_deref(),
        Some("the watch refused: access denied")
    );
    assert_eq!(album.why, album.files[0].why);
    assert_eq!(album.files[1].step, remove::Step::Removed);
    assert_eq!(report.items[1].step, remove::Step::Removed);
    assert_eq!(report.totals.removed, 2);
    assert!(
        report
            .line
            .starts_with("2 of 3 removed. 1 refused by the watch. "),
        "{}",
        report.line
    );
    // The folder that still holds a file stays.
    assert!(
        s.folders_on_watch()
            .contains(&"Music/Fixture Band/First Light".to_string())
    );
}

#[test]
fn a_file_already_gone_when_the_removal_gets_to_it_counts_as_removed() {
    let s = setup();
    s.copy(&[ALBUM, RAIN]);
    let watch = s.watch.sim().folder().to_path_buf();

    let report = s.remove_hooked(&ids(&[ALBUM, RAIN]), move |session| {
        session.on_delete(move |name| match name {
            // Another tool takes the next file off meanwhile.
            "1.mp3" => {
                std::fs::remove_file(watch.join(EVENING_ON_WATCH)).unwrap();
                None
            }
            // The file goes just before the delete: the watch knows it no
            // more.
            "rain.mp3" => {
                std::fs::remove_file(watch.join(RAIN_ON_WATCH)).unwrap();
                Some(WatchError::Refused(Refusal::NotFound))
            }
            _ => None,
        })
    });

    assert_eq!(
        steps(&report),
        [
            (MORNING_ON_WATCH.to_string(), remove::Step::Removed),
            (EVENING_ON_WATCH.to_string(), remove::Step::AlreadyGone),
            (RAIN_ON_WATCH.to_string(), remove::Step::AlreadyGone),
        ]
    );
    assert!(report.items.iter().all(|i| i.step == remove::Step::Removed));
    assert!(
        report.line.starts_with("3 of 3 removed. "),
        "{}",
        report.line
    );
    assert!(s.on_watch().is_empty());
}

#[test]
fn removing_the_same_things_again_removes_nothing_and_says_so() {
    let s = setup();
    s.copy(&[ALBUM]);
    s.remove(&ids(&[ALBUM]));

    let again = s.remove(&ids(&[ALBUM]));

    assert_eq!(again.state, RunState::Done);
    assert!(again.items.is_empty());
    assert_eq!(again.totals.files, 0);
    assert_eq!(
        again.line,
        "Nothing removed: nothing picked is on the watch."
    );
}

#[test]
fn an_unplug_during_a_removal_stops_it_and_says_how_many_were_removed_and_how_many_are_left() {
    let s = setup();
    s.copy(&[ALBUM, RAIN]);
    let sim = s.watch.sim().clone();

    let report = s.remove_hooked(&ids(&[ALBUM, RAIN]), move |session| {
        session.on_delete(move |name| {
            if name == "2.mp3" {
                sim.unplug();
            }
            None
        })
    });

    assert_eq!(report.state, RunState::Stopped);
    assert_eq!(
        steps(&report),
        [
            (MORNING_ON_WATCH.to_string(), remove::Step::Removed),
            (EVENING_ON_WATCH.to_string(), remove::Step::Left),
            (RAIN_ON_WATCH.to_string(), remove::Step::Left),
        ]
    );
    assert_eq!(
        report.line,
        "Stopped: the watch was unplugged. 1 of 3 removed, 2 left."
    );
    assert_eq!(report.reason.as_deref(), Some("The watch was unplugged."));
    assert_eq!(report.free, None);
    s.watch.sim().plug_in();
    assert_eq!(s.on_watch(), [EVENING_ON_WATCH, RAIN_ON_WATCH]);
}

#[test]
fn a_break_in_the_connection_stops_a_removal_and_it_does_not_go_on_by_itself() {
    let s = setup();
    s.copy(&[ALBUM, RAIN]);
    let sim = s.watch.sim().clone();

    let report = s.remove_hooked(&ids(&[ALBUM, RAIN]), move |session| {
        session.on_delete(move |name| {
            if name == "1.mp3" {
                sim.break_the_connection();
            }
            None
        })
    });

    assert_eq!(report.state, RunState::Stopped);
    assert_eq!(report.totals.removed, 0);
    assert_eq!(
        report.line,
        "Stopped: the watch was unplugged. 0 of 3 removed, 3 left."
    );
    assert_eq!(
        s.on_watch(),
        [MORNING_ON_WATCH, EVENING_ON_WATCH, RAIN_ON_WATCH]
    );
}

#[test]
fn cancel_stops_after_the_file_being_removed_and_the_result_says_how_many_are_left() {
    let s = setup();
    s.copy(&[ALBUM, RAIN]);
    let progress = Progress::new();
    let cancel = progress.clone();

    let report = s.remove_hooked_with(&ids(&[ALBUM, RAIN]), &progress, move |session| {
        session.on_delete(move |name| {
            if name == "1.mp3" {
                cancel.cancel();
            }
            None
        })
    });

    assert_eq!(report.state, RunState::Cancelled);
    assert_eq!(
        steps(&report),
        [
            (MORNING_ON_WATCH.to_string(), remove::Step::Removed),
            (EVENING_ON_WATCH.to_string(), remove::Step::Left),
            (RAIN_ON_WATCH.to_string(), remove::Step::Left),
        ]
    );
    assert_eq!(s.on_watch(), [EVENING_ON_WATCH, RAIN_ON_WATCH]);
    assert_eq!(
        report.line,
        format!(
            "Cancelled. 1 of 3 removed, 2 left. {} free now.",
            copy::size_text(s.free())
        )
    );
    assert_eq!(progress.report(), report);
}

#[test]
fn a_file_is_among_the_names_never_used_again_before_its_delete_is_issued() {
    let s = setup();
    s.copy(&[ALBUM]);
    let store = s.store.clone();
    let noted_before = Arc::new(std::sync::Mutex::new(Vec::new()));
    let noted = noted_before.clone();

    s.remove_hooked(&ids(&[ALBUM]), move |session| {
        session.on_delete(move |name| {
            if name.ends_with(".mp3") {
                let path = format!("Music/Fixture Band/First Light/{name}");
                let was_deleted = store.kept().was_deleted(&path);
                noted.lock().unwrap().push((name.to_string(), was_deleted));
            }
            None
        })
    });

    assert_eq!(
        *noted_before.lock().unwrap(),
        [("1.mp3".to_string(), true), ("2.mp3".to_string(), true)]
    );
}

#[test]
fn a_removed_item_copied_again_goes_under_a_new_file_name_and_shows_as_on_the_watch() {
    let s = setup();
    s.copy(&[ALBUM]);
    s.remove(&ids(&[ALBUM]));

    s.copy(&[ALBUM]);

    assert_eq!(
        s.on_watch(),
        [
            "Music/Fixture Band/First Light/1-2.mp3",
            "Music/Fixture Band/First Light/2-2.mp3"
        ]
    );
    let plan = s.plan(&ids(&[ALBUM]));
    assert_eq!(plan.files, 2);
}

#[test]
fn the_copy_record_no_longer_counts_a_removed_file_and_the_listening_state_stays() {
    let s = setup();
    s.copy(&[EPISODE, RAIN]);
    s.store
        .set(
            &[EPISODE.to_string()],
            garmin_music_manager::store::Listening::Finished,
        )
        .unwrap();

    s.remove(&ids(&[EPISODE]));

    let kept = s.store.kept();
    let record: Vec<&str> = kept
        .copied()
        .iter()
        .map(|c| c.watch_path.as_str())
        .collect();
    assert_eq!(record, [RAIN_ON_WATCH]);
    assert_eq!(
        kept.listening(EPISODE),
        garmin_music_manager::store::Listening::Finished
    );
}

#[test]
fn a_folder_the_watch_refuses_to_list_while_tidying_up_is_skipped_and_the_removal_still_ends_as_done()
 {
    let s = setup();
    s.copy(&[ALBUM, RAIN]);
    let sim = s.watch.sim().clone();

    let report = s.remove_hooked(&ids(&[ALBUM, RAIN]), move |session| {
        session.on_delete(move |name| {
            // Every file is on its way off; then the watch will not list the
            // album's folder any more.
            if name == "rain.mp3" {
                sim.refuse_to_list("Music/Fixture Band/First Light");
            }
            None
        })
    });

    assert_eq!(report.state, RunState::Done, "{}", report.line);
    assert_eq!(report.totals.removed, 3);
    assert!(
        report.line.starts_with("3 of 3 removed. "),
        "{}",
        report.line
    );
    assert_eq!(
        report.folders,
        ["Music/Other Band/Second Wind", "Music/Other Band"]
    );
    assert!(s.on_watch().is_empty());
}

// ---------- a watch folder ticked whole ----------

/// The watch folder the copy puts the album in.
const ALBUM_FOLDER: &str = "Music/Fixture Band/First Light";

#[test]
fn a_watch_folder_ticked_whole_by_its_files_is_one_item_named_by_the_album_its_files_agree_on() {
    let s = setup();
    s.copy(&[ALBUM]);

    let plan = s.plan(&with_paths(
        ids(&[]),
        &[MORNING_ON_WATCH, EVENING_ON_WATCH],
        false,
    ));

    assert_eq!(
        items(&plan),
        [(
            ALBUM_FOLDER.to_string(),
            "First Light".to_string(),
            vec![MORNING_ON_WATCH.to_string(), EVENING_ON_WATCH.to_string()]
        )]
    );
    assert_eq!(plan.items[0].kind, library::Kind::Music);
    assert_eq!((plan.files, plan.bytes), (2, 2 * 32_768));
    assert_eq!(plan.message, "2 files to remove. 65.5 kB comes free.");
}

#[test]
fn a_watch_folder_ticked_partly_is_one_item_per_file_named_by_its_file_name() {
    let s = setup();
    s.copy(&[ALBUM]);
    s.watch
        .put_foreign_fixture(&format!("{ALBUM_FOLDER}/3.mp3"), "untagged.mp3");

    let plan = s.plan(&with_paths(
        ids(&[]),
        &[MORNING_ON_WATCH, EVENING_ON_WATCH],
        false,
    ));

    assert_eq!(
        items(&plan),
        [
            (
                MORNING_ON_WATCH.to_string(),
                "1.mp3".to_string(),
                vec![MORNING_ON_WATCH.to_string()]
            ),
            (
                EVENING_ON_WATCH.to_string(),
                "2.mp3".to_string(),
                vec![EVENING_ON_WATCH.to_string()]
            ),
        ]
    );
}

#[test]
fn a_watch_folder_whose_files_do_not_agree_on_an_album_is_named_by_its_last_part() {
    let s = setup();
    // Another tool put two library tracks of two albums in one folder.
    s.watch
        .put_foreign_fixture("Music/Mix/Summer/morning.mp3", "morning.mp3");
    s.watch
        .put_foreign_fixture("Music/Mix/Summer/rain.mp3", "rain.mp3");

    let plan = s.plan(&with_paths(
        ids(&[]),
        &["Music/Mix/Summer/morning.mp3", "Music/Mix/Summer/rain.mp3"],
        false,
    ));

    assert_eq!(
        items(&plan),
        [(
            "Music/Mix/Summer".to_string(),
            "Summer".to_string(),
            vec![
                "Music/Mix/Summer/morning.mp3".to_string(),
                "Music/Mix/Summer/rain.mp3".to_string()
            ]
        )]
    );
}

/// The only copies of a plan as (id, name, watch paths of their files).
fn only_copies(plan: &Plan) -> Vec<(String, String, Vec<String>)> {
    items(&Plan {
        items: plan.only_copies.items.clone(),
        ..plan.clone()
    })
}

#[test]
fn a_watch_folder_of_files_only_the_watch_holds_ticked_whole_is_one_only_copy_that_goes_only_with_that_tick()
 {
    let s = setup();
    s.copy(&[RAIN]);
    // Untagged: the folder's last part names it.
    s.watch
        .put_foreign_fixture("Music/Tapes/Demo/a.mp3", "untagged.mp3");
    s.watch
        .put_foreign_fixture("Music/Tapes/Demo/b.mp3", "untagged.ogg");
    let demo = ["Music/Tapes/Demo/a.mp3", "Music/Tapes/Demo/b.mp3"];

    let without = s.plan(&with_paths(ids(&[RAIN]), &demo, false));

    assert_eq!(
        only_copies(&without),
        [(
            "Music/Tapes/Demo".to_string(),
            "Demo".to_string(),
            demo.map(String::from).to_vec()
        )]
    );
    assert_eq!(without.files, 1);

    let with = s.plan(&with_paths(ids(&[RAIN]), &demo, true));

    assert_eq!(with.only_copies.items, without.only_copies.items);
    assert_eq!(with.files, 3);
}

#[test]
fn a_watch_folder_ticked_whole_with_files_of_both_kinds_is_one_item_in_each_part_and_a_part_of_one_file_names_that_file()
 {
    let s = setup();
    s.copy(&[ALBUM]);
    // Of the same album, but not in the library: the watch's only copy.
    let flac = format!("{ALBUM_FOLDER}/flac.flac");
    s.watch.put_foreign_fixture(&flac, "tagged.flac");
    let picks = with_paths(ids(&[]), &[MORNING_ON_WATCH, &flac, EVENING_ON_WATCH], true);

    let plan = s.plan(&picks);

    assert_eq!(
        items(&plan),
        [(
            ALBUM_FOLDER.to_string(),
            "First Light".to_string(),
            vec![MORNING_ON_WATCH.to_string(), EVENING_ON_WATCH.to_string()]
        )]
    );
    assert_eq!(
        only_copies(&plan),
        [(flac.clone(), "flac.flac".to_string(), vec![flac.clone()])]
    );
    assert_eq!(plan.files, 3);
}

#[test]
fn files_directly_in_music_and_a_folder_of_one_file_keep_an_item_per_file() {
    let s = setup();
    s.watch.put_foreign_fixture("Music/a.mp3", "untagged.mp3");
    s.watch.put_foreign_fixture("Music/b.ogg", "untagged.ogg");
    s.watch
        .put_foreign_fixture("Music/Tapes/Single/c.mp3", "untagged.mp3");

    let plan = s.plan(&with_paths(
        ids(&[]),
        &["Music/a.mp3", "Music/b.ogg", "Music/Tapes/Single/c.mp3"],
        true,
    ));

    assert_eq!(
        only_copies(&plan),
        [
            (
                "Music/a.mp3".to_string(),
                "a.mp3".to_string(),
                vec!["Music/a.mp3".to_string()]
            ),
            (
                "Music/b.ogg".to_string(),
                "b.ogg".to_string(),
                vec!["Music/b.ogg".to_string()]
            ),
            (
                "Music/Tapes/Single/c.mp3".to_string(),
                "c.mp3".to_string(),
                vec!["Music/Tapes/Single/c.mp3".to_string()]
            ),
        ]
    );
}

#[test]
fn an_album_ticked_in_the_library_and_its_watch_folder_ticked_in_the_pane_is_planned_once() {
    let s = setup();
    s.copy(&[ALBUM]);

    let plan = s.plan(&with_paths(
        ids(&[ALBUM]),
        &[MORNING_ON_WATCH, EVENING_ON_WATCH],
        false,
    ));

    assert_eq!(
        items(&plan),
        [(
            ALBUM.to_string(),
            "First Light".to_string(),
            vec![MORNING_ON_WATCH.to_string(), EVENING_ON_WATCH.to_string()]
        )]
    );
    assert_eq!((plan.files, plan.bytes), (2, 2 * 32_768));
}

#[test]
fn a_watch_folder_ticked_whole_is_removed_with_its_key_and_the_report_has_one_item_for_it() {
    let s = setup();
    s.copy(&[ALBUM, RAIN]);
    let whole = with_paths(ids(&[]), &[MORNING_ON_WATCH, EVENING_ON_WATCH], false);
    let key = s.plan(&whole).key;

    assert_ne!(
        s.plan(&with_paths(ids(&[]), &[MORNING_ON_WATCH], false))
            .key,
        key,
        "one file fewer"
    );

    let report = s.remove_with_key(&whole, &key);

    assert_eq!(report.state, RunState::Done, "{}", report.line);
    assert_eq!(s.on_watch(), [RAIN_ON_WATCH]);
    let one: Vec<(&str, &str, remove::Step)> = report
        .items
        .iter()
        .map(|i| (i.id.as_str(), i.name.as_str(), i.step))
        .collect();
    assert_eq!(one, [(ALBUM_FOLDER, "First Light", remove::Step::Removed)]);
    assert_eq!(
        steps(&report),
        [
            (MORNING_ON_WATCH.to_string(), remove::Step::Removed),
            (EVENING_ON_WATCH.to_string(), remove::Step::Removed),
        ]
    );
    assert!(
        report.line.starts_with("2 of 2 removed. "),
        "{}",
        report.line
    );
}

#[test]
fn a_file_of_a_folded_watch_folder_the_watch_refuses_is_named_under_that_one_item_and_the_others_go()
 {
    let s = setup();
    s.copy(&[ALBUM]);

    let report = s.remove_hooked(
        &with_paths(ids(&[]), &[MORNING_ON_WATCH, EVENING_ON_WATCH], false),
        |session| {
            session.on_delete(|name| {
                (name == "1.mp3")
                    .then(|| WatchError::Refused(Refusal::Other("access denied".into())))
            })
        },
    );

    assert_eq!(report.state, RunState::Done);
    assert_eq!(s.on_watch(), [MORNING_ON_WATCH]);
    assert_eq!(report.items.len(), 1);
    let album = &report.items[0];
    assert_eq!(album.id, ALBUM_FOLDER);
    assert_eq!(album.step, remove::Step::Refused);
    assert_eq!(
        album.why.as_deref(),
        Some("the watch refused: access denied")
    );
    assert_eq!(
        steps(&report),
        [
            (MORNING_ON_WATCH.to_string(), remove::Step::Refused),
            (EVENING_ON_WATCH.to_string(), remove::Step::Removed),
        ]
    );
}

#[test]
fn the_episodes_of_one_show_ticked_whole_are_one_item_of_kind_podcast() {
    let s = setup();
    s.watch
        .put_foreign_fixture("Podcasts/Talk/a.mp3", "untagged.mp3");
    s.watch
        .put_foreign_fixture("Podcasts/Talk/b.mp3", "untagged.ogg");

    let plan = s.plan(&with_paths(
        ids(&[]),
        &["Podcasts/Talk/a.mp3", "Podcasts/Talk/b.mp3"],
        true,
    ));

    assert_eq!(
        only_copies(&plan),
        [(
            "Podcasts/Talk".to_string(),
            "Talk".to_string(),
            vec![
                "Podcasts/Talk/a.mp3".to_string(),
                "Podcasts/Talk/b.mp3".to_string()
            ]
        )]
    );
    assert_eq!(plan.only_copies.items[0].kind, library::Kind::Podcast);
}

#[test]
fn a_list_ticked_in_a_watch_folder_ticked_whole_stays_an_item_of_its_own() {
    let s = setup();
    s.watch
        .put_foreign_fixture("Music/Tapes/Demo/a.mp3", "untagged.mp3");
    s.watch
        .put_foreign_fixture("Music/Tapes/Demo/b.mp3", "untagged.ogg");
    s.watch
        .put_foreign("Music/Tapes/Demo/Mix.m3u8", b"0:/MUSIC/A.MP3\r\n");

    let plan = s.plan(&with_paths(
        ids(&[]),
        &[
            "Music/Tapes/Demo/a.mp3",
            "Music/Tapes/Demo/Mix.m3u8",
            "Music/Tapes/Demo/b.mp3",
        ],
        true,
    ));

    assert_eq!(
        only_copies(&plan),
        [
            (
                "Music/Tapes/Demo".to_string(),
                "Demo".to_string(),
                vec![
                    "Music/Tapes/Demo/a.mp3".to_string(),
                    "Music/Tapes/Demo/b.mp3".to_string()
                ]
            ),
            (
                "Music/Tapes/Demo/Mix.m3u8".to_string(),
                "Mix".to_string(),
                vec!["Music/Tapes/Demo/Mix.m3u8".to_string()]
            ),
        ]
    );
}
