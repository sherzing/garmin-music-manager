//! Tests at the Remove seam for playlists (spec slice 03, RP3, RL1 to RL4):
//! a ticked playlist takes its list off, and a list this tool wrote never
//! names a track it removed. Each test builds the filter library (see
//! `common::filter_library`) with a playlist folder `Playlists` in a temp
//! folder, copies onto a simulated watch what it needs there, and then
//! removes.

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::watch::{Hooked, WatchUnderTest, simulated_with_capacity};
use garmin_music_manager::config::LibraryConfig;
use garmin_music_manager::copy::{self, ListAction, RunState, Tools};
use garmin_music_manager::library::{self, Library};
use garmin_music_manager::remove::{self, Picks, Plan, Progress, Report};
use garmin_music_manager::store::Store;
use garmin_music_manager::watch::{ListCheck, Stop};

/// The filter library with a playlist folder in a temp folder, its scan,
/// the state store, a simulated watch and the copy's tools.
struct Setup {
    _dir: tempfile::TempDir,
    library: Library,
    store: Arc<Store>,
    watch: WatchUnderTest,
    _temp: tempfile::TempDir,
    tools: Tools,
}

/// Album "First Light" (`Music/Band/First Light/1.mp3` "Morning Song",
/// `2.mp3` "Evening Song"), the loose track `Music/rain.mp3` "Rain Song",
/// the show's `Podcasts/Show/ep.mp3`, and the empty playlist folder
/// `Playlists`; then what `more` adds.
fn setup_with(more: impl FnOnce(&Path)) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    common::filter_library(dir.path());
    let share = dir.path().join("share");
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
        _dir: dir,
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

const ROAD_TRIP: &str = "playlist:Road Trip.m3u8";
const RAIN_ID: &str = "music:rain.mp3";
const EVENING_ID: &str = "music:Band/First Light/2.mp3";

/// Where the copy puts those on the watch.
const ROAD_TRIP_ON_WATCH: &str = "Music/Road Trip.m3u8";
const RAIN_ON_WATCH: &str = "Music/Other Band/Second Wind/rain.mp3";
const MORNING_ON_WATCH: &str = "Music/Fixture Band/First Light/1.mp3";
const EVENING_ON_WATCH: &str = "Music/Fixture Band/First Light/2.mp3";

fn ids(ids: &[&str]) -> Picks {
    Picks {
        ids: ids.iter().map(|s| s.to_string()).collect(),
        ..Picks::default()
    }
}

fn with_paths(picks: Picks, paths: &[&str], only_copies: bool) -> Picks {
    Picks {
        watch_paths: paths.iter().map(|s| s.to_string()).collect(),
        only_copies,
        ..picks
    }
}

impl Setup {
    /// Copies `ids` onto the watch; every file and list must arrive.
    fn copy(&self, ids: &[&str]) -> copy::Report {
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
        report
    }

    fn copy_plan(&self, ids: &[&str]) -> copy::Plan {
        let mut session = self.watch.open();
        let now = copy::look(session.as_mut(), &Stop::new()).unwrap();
        let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        copy::plan(&self.library, &ids, &now, &self.store.kept(), &self.tools).unwrap()
    }

    fn plan(&self, picks: &Picks) -> Plan {
        let mut session = self.watch.open();
        let now = copy::look(session.as_mut(), &Stop::new()).unwrap();
        remove::plan(&self.library, picks, &now, &self.store.kept()).unwrap()
    }

    /// Plans `picks` and removes what the plan shows.
    fn remove(&self, picks: &Picks) -> Report {
        self.remove_hooked(picks, |session| session)
    }

    /// Plans `picks` and removes them through a session whose deletes and
    /// sends go past `hooked` first.
    fn remove_hooked(&self, picks: &Picks, hooked: impl FnOnce(Hooked) -> Hooked) -> Report {
        let key = self.plan(picks).key;
        let mut session = hooked(Hooked::new(self.watch.open()));
        remove::run(
            &self.library,
            picks,
            &key,
            &mut session,
            &self.store,
            self.tools.list_check,
            &Progress::new(),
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
fn a_ticked_playlist_removes_its_list_only_and_its_tracks_stay() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    s.copy(&[ROAD_TRIP]);

    let plan = s.plan(&ids(&[ROAD_TRIP]));
    let report = s.remove(&ids(&[ROAD_TRIP]));

    assert_eq!(
        items(&plan),
        [(
            ROAD_TRIP.to_string(),
            "Road Trip".to_string(),
            vec![ROAD_TRIP_ON_WATCH.to_string()]
        )]
    );
    assert!(plan.only_copies.items.is_empty());
    assert!(plan.lists.is_empty());
    assert_eq!(report.state, RunState::Done);
    assert_eq!(report.totals.removed, 1);
    assert_eq!(s.watch_bytes(ROAD_TRIP_ON_WATCH), None);
    assert_eq!(s.audio_on_watch(), [EVENING_ON_WATCH, RAIN_ON_WATCH]);
    assert!(s.store.kept().lists().is_empty());
    assert!(s.watch.sim().folder().join("Music").is_dir());
}

#[test]
fn a_list_from_elsewhere_with_exactly_the_playlists_tracks_counts_as_the_playlist_and_goes_with_its_tick()
 {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    s.copy(&[RAIN_ID, EVENING_ID]);
    let foreign = format!(
        "0:/{}\r\n0:/{}\r\n",
        RAIN_ON_WATCH.to_uppercase(),
        EVENING_ON_WATCH.to_uppercase()
    );
    s.watch
        .put_foreign("Music/Road Trip.m3u", foreign.as_bytes());

    let plan = s.plan(&ids(&[ROAD_TRIP]));
    let report = s.remove(&ids(&[ROAD_TRIP]));

    assert_eq!(
        items(&plan),
        [(
            ROAD_TRIP.to_string(),
            "Road Trip".to_string(),
            vec!["Music/Road Trip.m3u".to_string()]
        )]
    );
    assert!(plan.only_copies.items.is_empty());
    assert_eq!(report.totals.removed, 1);
    assert_eq!(s.watch_bytes("Music/Road Trip.m3u"), None);
    assert_eq!(s.audio_on_watch(), [EVENING_ON_WATCH, RAIN_ON_WATCH]);
}

#[test]
fn a_list_this_tool_did_not_write_goes_only_when_ticked_in_the_watch_pane_with_the_only_copy_tick()
{
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN, EVENING]));
    s.copy(&[ROAD_TRIP]);
    let gym = format!("0:/{}\r\n", RAIN_ON_WATCH.to_uppercase());
    s.watch.put_foreign("Music/Gym.m3u", gym.as_bytes());
    let picks = |only_copies| {
        with_paths(
            ids(&[]),
            &["Music/Gym.m3u", ROAD_TRIP_ON_WATCH],
            only_copies,
        )
    };

    let without = s.plan(&picks(false));

    // The list this tool wrote is no only copy: the library holds it.
    assert_eq!(
        items(&without),
        [(
            ROAD_TRIP_ON_WATCH.to_string(),
            "Road Trip".to_string(),
            vec![ROAD_TRIP_ON_WATCH.to_string()]
        )]
    );
    let only: Vec<(&str, &str)> = without
        .only_copies
        .items
        .iter()
        .map(|i| (i.name.as_str(), i.files[0].watch_path.as_str()))
        .collect();
    assert_eq!(only, [("Gym", "Music/Gym.m3u")]);
    assert_eq!(without.files, 1);

    s.remove(&picks(false));

    assert_eq!(s.watch_bytes(ROAD_TRIP_ON_WATCH), None);
    assert_eq!(s.watch_bytes("Music/Gym.m3u").unwrap(), gym.as_bytes());

    s.remove(&picks(true));

    assert_eq!(s.watch_bytes("Music/Gym.m3u"), None);
    assert_eq!(s.audio_on_watch(), [EVENING_ON_WATCH, RAIN_ON_WATCH]);
}

const MORNING_LIST: &str = "playlist:Morning.m3u8";
const MORNING_ID: &str = "music:Band/First Light/1.mp3";

/// Road Trip (rain, evening) and Morning (morning) copied by this tool,
/// and Gym (rain, morning) put there by another.
fn three_lists() -> Setup {
    let s = setup_with(|share| {
        list(share, "Road Trip.m3u8", &[RAIN, EVENING]);
        list(share, "Morning.m3u8", &[MORNING]);
    });
    s.copy(&[ROAD_TRIP, MORNING_LIST]);
    let gym = format!(
        "0:/{}\r\n0:/{}\r\n",
        RAIN_ON_WATCH.to_uppercase(),
        MORNING_ON_WATCH.to_uppercase()
    );
    s.watch.put_foreign("Music/Gym.m3u", gym.as_bytes());
    s
}

#[test]
fn the_plan_names_every_list_that_names_a_file_about_to_go_and_what_happens_to_it() {
    let s = three_lists();

    let plan = s.plan(&ids(&[EVENING_ID, MORNING_ID]));

    let lists: Vec<(&str, &str, remove::ListAction, usize, &str)> = plan
        .lists
        .iter()
        .map(|l| {
            (
                l.watch_path.as_str(),
                l.name.as_str(),
                l.action,
                l.names,
                l.line.as_str(),
            )
        })
        .collect();
    assert_eq!(
        lists,
        [
            (
                "Music/Gym.m3u",
                "Gym",
                remove::ListAction::LeaveAsItIs,
                1,
                "Names 1 of these and is left as it is."
            ),
            (
                "Music/Morning.m3u8",
                "Morning",
                remove::ListAction::TakeOff,
                1,
                "Will be taken off: no track left."
            ),
            (
                ROAD_TRIP_ON_WATCH,
                "Road Trip",
                remove::ListAction::WriteAgain,
                1,
                "Will be written again without 1 track."
            ),
        ]
    );
    // Two tracks and the list taken off.
    assert_eq!((plan.files, plan.bytes), (3, 3 * 32_768));
    assert_ne!(plan.key, s.plan(&ids(&[EVENING_ID])).key);

    let with_morning = s.plan(&ids(&[EVENING_ID, MORNING_ID, MORNING_LIST]));

    let paths: Vec<&str> = with_morning
        .lists
        .iter()
        .map(|l| l.watch_path.as_str())
        .collect();
    assert_eq!(paths, ["Music/Gym.m3u", ROAD_TRIP_ON_WATCH]);
    assert_eq!(with_morning.files, 3);
}

/// The lists of a report as (watch path, step).
fn list_steps(report: &Report) -> Vec<(String, remove::ListStep)> {
    report
        .lists
        .iter()
        .map(|l| (l.watch_path.clone(), l.step))
        .collect()
}

#[test]
fn before_a_track_is_removed_every_list_this_tool_wrote_that_names_it_is_written_again_without_it()
{
    let s = three_lists();
    let watch = s.watch.sim().folder().to_path_buf();
    let road_trip_when_the_track_went = Arc::new(std::sync::Mutex::new(None));
    let seen = road_trip_when_the_track_went.clone();

    let report = s.remove_hooked(&ids(&[EVENING_ID]), move |session| {
        session.on_delete(move |name| {
            if name == "2.mp3" {
                *seen.lock().unwrap() =
                    std::fs::read_to_string(watch.join(ROAD_TRIP_ON_WATCH)).ok();
            }
            None
        })
    });

    assert_eq!(report.state, RunState::Done);
    let then = road_trip_when_the_track_went
        .lock()
        .unwrap()
        .clone()
        .unwrap();
    assert!(!then.contains("2.MP3") && !then.contains("2.mp3"), "{then}");
    assert_eq!(
        s.list_lines(ROAD_TRIP_ON_WATCH),
        watch_form(&[RAIN_ON_WATCH])
    );
    assert_eq!(
        list_steps(&report),
        [(
            ROAD_TRIP_ON_WATCH.to_string(),
            remove::ListStep::WrittenAgain
        )]
    );
    assert_eq!(report.lists[0].line, "Written again without 1 track.");
    assert_eq!(s.audio_on_watch(), [MORNING_ON_WATCH, RAIN_ON_WATCH]);
    // The list from elsewhere that names no removed track is as it was.
    assert!(s.watch_bytes("Music/Gym.m3u").is_some());
    assert!(s.store.kept().wrote_list(ROAD_TRIP_ON_WATCH));
}

#[test]
fn a_playlist_whose_list_was_written_again_shows_as_changed_and_copying_it_again_brings_the_track_back()
 {
    let s = three_lists();
    s.remove(&ids(&[EVENING_ID]));

    let plan = s.copy_plan(&[ROAD_TRIP]);

    assert_eq!(plan.playlists[0].list, ListAction::Replace);
    assert_eq!(plan.files, 1);

    s.copy(&[ROAD_TRIP]);

    let evening_again = "Music/Fixture Band/First Light/2-2.mp3";
    assert_eq!(
        s.list_lines(ROAD_TRIP_ON_WATCH),
        watch_form(&[RAIN_ON_WATCH, evening_again])
    );
    assert_eq!(
        s.audio_on_watch(),
        [MORNING_ON_WATCH, evening_again, RAIN_ON_WATCH]
    );
}

#[test]
fn a_list_this_tool_wrote_with_no_track_left_is_taken_off() {
    let s = three_lists();

    let report = s.remove(&ids(&[MORNING_ID]));

    assert_eq!(report.state, RunState::Done);
    assert_eq!(s.watch_bytes("Music/Morning.m3u8"), None);
    assert!(!s.store.kept().wrote_list("Music/Morning.m3u8"));
    assert_eq!(
        list_steps(&report),
        [
            ("Music/Gym.m3u".to_string(), remove::ListStep::LeftAsItIs),
            ("Music/Morning.m3u8".to_string(), remove::ListStep::TakenOff),
        ]
    );
    assert_eq!(report.lists[1].line, "Taken off: no track left.");
    assert_eq!((report.totals.files, report.totals.removed), (2, 2));
    assert_eq!(s.audio_on_watch(), [EVENING_ON_WATCH, RAIN_ON_WATCH]);
}

#[test]
fn a_list_from_elsewhere_that_names_a_removed_track_is_left_as_it_is() {
    let s = three_lists();
    let gym = s.watch_bytes("Music/Gym.m3u").unwrap();

    let report = s.remove(&ids(&[RAIN_ID]));

    assert_eq!(s.watch_bytes("Music/Gym.m3u").unwrap(), gym);
    assert_eq!(
        report.lists[0].line,
        "Names 1 of these and is left as it is."
    );
    assert_eq!(s.audio_on_watch(), [MORNING_ON_WATCH, EVENING_ON_WATCH]);
}

#[test]
fn when_a_list_cannot_be_written_again_the_tracks_it_names_stay_and_the_result_says_so() {
    let s = three_lists();

    let report = s.remove_hooked(&ids(&[EVENING_ID, MORNING_ID]), |session| {
        session.on_send(|name| {
            (name == "Road Trip.m3u8").then(|| {
                garmin_music_manager::watch::WatchError::Refused(
                    garmin_music_manager::watch::Refusal::Other("the watch is busy".into()),
                )
            })
        })
    });

    assert_eq!(report.state, RunState::Done);
    let road_trip = &report.lists[2];
    assert_eq!(road_trip.step, remove::ListStep::NotWritten);
    assert_eq!(
        road_trip.line,
        "Could not be written again (the watch refused: the watch is busy). It is no longer \
         on the watch, and the tracks it named stay. Copy the playlist again to bring it back."
    );
    assert_eq!(s.watch_bytes(ROAD_TRIP_ON_WATCH), None);
    let evening = &report.items[0];
    assert_eq!(evening.step, remove::Step::Left);
    assert_eq!(
        evening.files[0].why.as_deref(),
        Some("the playlist Road Trip could not be written again without it")
    );
    assert_eq!(s.audio_on_watch(), [EVENING_ON_WATCH, RAIN_ON_WATCH]);
    assert!(
        report.line.starts_with(
            "2 of 3 removed. 1 left: a playlist that names it could not be written again. "
        ),
        "{}",
        report.line
    );
}

#[test]
fn a_list_the_watch_rewrites_in_its_own_form_between_the_plan_and_the_removal_is_still_the_same_removal()
 {
    let s = setup_with(|share| {
        list(share, "Road Trip.m3u8", &[RAIN, EVENING]);
        list(share, "Morning.m3u8", &[MORNING]);
    });
    // The copy's read-back gives up after six readings as sent; the plan's
    // look lists the lists as sent and then reads them, which makes the
    // simulated watch rewrite them.
    s.watch.sim().put_off_list_rewrites(5);
    s.copy(&[ROAD_TRIP, MORNING_LIST]);
    let picks = ids(&[ROAD_TRIP, MORNING_ID]);

    let plan = s.plan(&picks);
    let rewritten = s.watch_bytes(ROAD_TRIP_ON_WATCH).unwrap().len() as u64;
    assert_ne!(plan.items[0].files[0].size, rewritten, "not rewritten");
    let mut session = s.watch.open();
    let report = remove::run(
        &s.library,
        &picks,
        &plan.key,
        session.as_mut(),
        &s.store,
        s.tools.list_check,
        &Progress::new(),
    );

    assert_eq!(plan.lists[0].action, remove::ListAction::TakeOff);
    assert_eq!(report.state, RunState::Done, "{}", report.line);
}

#[test]
fn a_list_this_tool_wrote_that_cannot_be_read_now_is_named_in_the_plan_and_does_not_hold_the_removal_back()
 {
    let s = three_lists();
    s.watch.sim().refuse_to_read_lists(true);
    let road_trip = s.watch_bytes(ROAD_TRIP_ON_WATCH).unwrap();

    let plan = s.plan(&ids(&[EVENING_ID]));

    let unread = "This playlist could not be read, so the app cannot tell whether it names any \
                  of these. It is left as it is.";
    let lists: Vec<(&str, remove::ListAction, &str)> = plan
        .lists
        .iter()
        .map(|l| (l.watch_path.as_str(), l.action, l.line.as_str()))
        .collect();
    // The list from elsewhere that cannot be read gets no line.
    assert_eq!(
        lists,
        [
            ("Music/Morning.m3u8", remove::ListAction::NotRead, unread),
            (ROAD_TRIP_ON_WATCH, remove::ListAction::NotRead, unread),
        ]
    );
    assert_eq!(plan.files, 1);

    let report = s.remove(&ids(&[EVENING_ID]));

    assert_eq!(report.state, RunState::Done, "{}", report.line);
    assert_eq!(report.lists[1].step, remove::ListStep::LeftAsItIs);
    assert_eq!(report.lists[1].line, unread);
    assert_eq!(s.watch_bytes(ROAD_TRIP_ON_WATCH).unwrap(), road_trip);
    assert_eq!(s.audio_on_watch(), [MORNING_ON_WATCH, RAIN_ON_WATCH]);
}

#[test]
fn a_list_that_cannot_be_read_is_no_part_of_the_key() {
    let s = setup_with(|share| list(share, "Road Trip.m3u8", &[RAIN]));
    s.copy(&[ROAD_TRIP, EVENING_ID]);
    let readable = s.plan(&ids(&[EVENING_ID])).key;

    s.watch.sim().refuse_to_read_lists(true);

    assert_eq!(s.plan(&ids(&[EVENING_ID])).key, readable);
}

/// Bead 4vy.9: a playlist's track that lies outside the music folders is
/// in the library (spec 02 PV6). Ticked in the watch pane by its watch
/// path, with nothing else ticked and the only-copy tick off, it is a
/// normal item: it goes, and the list this tool wrote that names it is
/// written again without it.
#[test]
fn a_playlists_track_outside_the_music_folders_ticked_by_its_watch_path_is_a_normal_item() {
    const FAR: &str = "../Elsewhere/far.mp3";
    const FAR_ON_WATCH: &str = "Music/Far Band/Away/far.mp3";
    let s = setup_with(|share| {
        let far = common::put(share, "Elsewhere/far.mp3", "untagged.mp3");
        common::set_tags(&far, "Far Song", "Far Band", "Away");
        list(share, "Road Trip.m3u8", &[RAIN, FAR]);
    });
    s.copy(&[ROAD_TRIP]);
    let picks = with_paths(ids(&[]), &[FAR_ON_WATCH], false);

    let plan = s.plan(&picks);
    let report = s.remove(&picks);

    assert!(
        plan.only_copies.items.is_empty(),
        "planned as an only copy: {:?}",
        plan.only_copies.items
    );
    assert_eq!(
        items(&plan)
            .into_iter()
            .map(|(_, _, files)| files)
            .collect::<Vec<_>>(),
        [vec![FAR_ON_WATCH.to_string()]]
    );
    assert_eq!(plan.files, 1);
    assert_eq!(
        plan.lists
            .iter()
            .map(|l| (l.watch_path.as_str(), l.action))
            .collect::<Vec<_>>(),
        [(ROAD_TRIP_ON_WATCH, remove::ListAction::WriteAgain)]
    );
    assert_eq!(report.state, RunState::Done, "{}", report.line);
    assert_eq!(report.totals.removed, 1);
    assert_eq!(s.watch_bytes(FAR_ON_WATCH), None);
    assert_eq!(
        s.list_lines(ROAD_TRIP_ON_WATCH),
        watch_form(&[RAIN_ON_WATCH])
    );
}
