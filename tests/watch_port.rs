//! Tests at the watch port seam. The contract suite takes a way to get a
//! watch, so the same tests can run against the real watch later (behind an
//! environment switch, bead .11). For now they run against the simulated
//! watch. The fault switches can only be thrown on a simulated watch.

mod common;

use common::watch::{WatchUnderTest, data, top_folder, unique_name};
use garmin_music_manager::watch::simulated::SimulatedWatch;
use garmin_music_manager::watch::{Handle, ObjectTags, Refusal, Stop, WatchError};

/// The contract every watch keeps. Each test uses only files and folders it
/// makes itself, under names no run has used before, and removes them again,
/// so the suite can run against a real watch with music on it.
mod contract {
    use super::*;

    pub fn the_top_holds_the_music_podcasts_and_audiobooks_folders(w: &WatchUnderTest) {
        let mut session = w.open();

        let top = session.list(Handle::TOP, &Stop::new()).unwrap();

        for name in ["Music", "Podcasts", "Audiobooks"] {
            assert!(
                top.iter().any(|o| o.is_folder && o.name == name),
                "no {name} folder in {top:?}"
            );
        }
    }

    pub fn a_sent_file_is_listed_in_its_folder_with_its_size(w: &WatchUnderTest) {
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let name = unique_name("mp3");

        let handle = session
            .send(music, &name, 5000, &mut &data(5000)[..], &Stop::new())
            .unwrap();

        let listed = session.list(music, &Stop::new()).unwrap();
        let file = listed.iter().find(|o| o.name == name).expect("listed");
        assert_eq!(
            (file.handle, file.size, file.is_folder),
            (handle, 5000, false)
        );
        session.delete(handle, &Stop::new()).unwrap();
    }

    pub fn a_send_onto_an_existing_name_is_refused_and_the_file_stays(w: &WatchUnderTest) {
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let name = unique_name("mp3");
        session
            .send(music, &name, 5000, &mut &data(5000)[..], &Stop::new())
            .unwrap();

        let again = session.send(music, &name, 3000, &mut &[7u8; 3000][..], &Stop::new());

        assert_eq!(again, Err(WatchError::Refused(Refusal::AlreadyThere)));
        let listed = session.list(music, &Stop::new()).unwrap();
        let same_name: Vec<_> = listed.iter().filter(|o| o.name == name).collect();
        assert_eq!(same_name.len(), 1);
        assert_eq!(same_name[0].size, 5000);
        let mut back = Vec::new();
        session
            .read(same_name[0].handle, &mut back, &Stop::new())
            .unwrap();
        assert!(back == data(5000), "the file on the watch changed");
        session.delete(same_name[0].handle, &Stop::new()).unwrap();
    }

    pub fn a_sent_file_reads_back_byte_for_byte(w: &WatchUnderTest) {
        let mut session = w.open();
        let podcasts = top_folder(session.as_mut(), "Podcasts");
        let name = unique_name("mp3");
        let sent = data(200_000);
        let handle = session
            .send(podcasts, &name, 200_000, &mut &sent[..], &Stop::new())
            .unwrap();

        let mut back = Vec::new();
        session.read(handle, &mut back, &Stop::new()).unwrap();

        assert!(back == sent, "read {} bytes, they differ", back.len());
        session.delete(handle, &Stop::new()).unwrap();
    }

    pub fn a_deleted_file_is_gone(w: &WatchUnderTest) {
        let mut session = w.open();
        let audiobooks = top_folder(session.as_mut(), "Audiobooks");
        let name = unique_name("m4b");
        let handle = session
            .send(audiobooks, &name, 1000, &mut &data(1000)[..], &Stop::new())
            .unwrap();

        session.delete(handle, &Stop::new()).unwrap();

        let listed = session.list(audiobooks, &Stop::new()).unwrap();
        assert!(listed.iter().all(|o| o.name != name), "still listed");
        assert_eq!(
            session.read(handle, &mut Vec::new(), &Stop::new()),
            Err(WatchError::Refused(Refusal::NotFound))
        );
    }

    pub fn a_folder_made_by_name_holds_files_and_is_deleted_only_when_empty(w: &WatchUnderTest) {
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let name = unique_name("folder");
        let folder = session.create_folder(music, &name, &Stop::new()).unwrap();
        let file = session
            .send(folder, "track.mp3", 100, &mut &data(100)[..], &Stop::new())
            .unwrap();

        let listed = session.list(music, &Stop::new()).unwrap();
        let made = listed.iter().find(|o| o.name == name).expect("listed");
        assert_eq!((made.handle, made.is_folder), (folder, true));
        let inside = session.list(folder, &Stop::new()).unwrap();
        assert_eq!(inside.len(), 1);
        assert_eq!(
            (inside[0].name.as_str(), inside[0].size),
            ("track.mp3", 100)
        );
        assert_eq!(
            session.create_folder(music, &name, &Stop::new()),
            Err(WatchError::Refused(Refusal::AlreadyThere))
        );
        assert_eq!(
            session.delete(folder, &Stop::new()),
            Err(WatchError::Refused(Refusal::NotEmpty))
        );
        session.delete(file, &Stop::new()).unwrap();
        session.delete(folder, &Stop::new()).unwrap();
        let listed = session.list(music, &Stop::new()).unwrap();
        assert!(listed.iter().all(|o| o.name != name), "still listed");
    }

    pub fn a_name_that_is_a_path_or_empty_is_refused(w: &WatchUnderTest) {
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");

        for name in ["", ".", "..", "../escape.mp3", "a/b.mp3", "a\\b.mp3"] {
            assert_eq!(
                session.send(music, name, 10, &mut &data(10)[..], &Stop::new()),
                Err(WatchError::Refused(Refusal::BadName)),
                "send {name:?}"
            );
            assert_eq!(
                session.create_folder(music, name, &Stop::new()),
                Err(WatchError::Refused(Refusal::BadName)),
                "folder {name:?}"
            );
        }
    }

    pub fn a_send_bigger_than_the_free_space_is_refused_and_leaves_nothing(w: &WatchUnderTest) {
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let free = session.space(&Stop::new()).unwrap().free;
        let name = unique_name("mp3");

        let sent = session.send(
            music,
            &name,
            free + 1,
            &mut std::io::repeat(1),
            &Stop::new(),
        );

        assert_eq!(sent, Err(WatchError::Refused(Refusal::Full)));
        let listed = session.list(music, &Stop::new()).unwrap();
        assert!(listed.iter().all(|o| o.name != name), "left on the watch");
    }
}

/// Tests that need the simulated watch: files put there by another tool, and
/// the fault switches.
mod simulated_watch {
    use super::*;
    use common::watch::simulated;
    use std::time::{Duration, Instant};

    #[test]
    fn a_file_another_tool_put_on_the_watch_is_listed_with_size_time_and_tags() {
        let w = simulated();
        w.put_foreign_fixture("Music/Band/First Light/morning.mp3", "morning.mp3");
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");

        let band = session.list(music, &Stop::new()).unwrap();
        assert_eq!(band.len(), 1);
        assert_eq!((band[0].name.as_str(), band[0].is_folder), ("Band", true));
        let album = session.list(band[0].handle, &Stop::new()).unwrap();
        assert_eq!(album[0].name, "First Light");
        let files = session.list(album[0].handle, &Stop::new()).unwrap();

        assert_eq!(files.len(), 1);
        let file = &files[0];
        assert_eq!(file.name, "morning.mp3");
        assert!(!file.is_folder);
        assert_eq!(file.size, 1472);
        assert!(
            file.modified.unwrap() > 1_700_000_000,
            "{:?}",
            file.modified
        );
        assert_eq!(
            file.tags,
            ObjectTags {
                title: Some("Morning Song".into()),
                artist: Some("Fixture Band".into()),
                album: Some("First Light".into()),
            }
        );
    }

    #[test]
    fn space_is_the_fixed_capacity_and_files_on_the_watch_use_it() {
        let w = common::watch::simulated_with_capacity(10_000_000);
        let mut session = w.open();
        let before = session.space(&Stop::new()).unwrap();

        w.put_foreign_fixture("Podcasts/Show/episode.mp3", "episode.mp3");
        let after = session.space(&Stop::new()).unwrap();

        assert_eq!(before.capacity, 10_000_000);
        assert_eq!(after.capacity, 10_000_000);
        assert_eq!(before.free - after.free, 1459);
    }

    #[test]
    fn a_watch_that_is_not_plugged_in_cannot_be_opened_until_it_is() {
        let w = simulated();
        w.sim().unplug();

        assert_eq!(w.watch.open(w.limits).err(), Some(WatchError::NoWatch));

        w.sim().plug_in();
        assert!(w.watch.open(w.limits).is_ok());
    }

    #[test]
    fn after_the_cable_is_pulled_the_open_session_says_unplugged_even_once_it_is_back() {
        let w = simulated();
        let mut session = w.open();

        w.sim().unplug();
        assert_eq!(session.space(&Stop::new()), Err(WatchError::Unplugged));
        assert_eq!(
            session.list(Handle::TOP, &Stop::new()).err(),
            Some(WatchError::Unplugged)
        );

        w.sim().plug_in();
        assert_eq!(session.space(&Stop::new()), Err(WatchError::Unplugged));
        assert!(w.watch.open(w.limits).is_ok(), "a new session works");
    }

    #[test]
    fn a_watch_held_by_another_program_cannot_be_opened_until_it_lets_go() {
        let w = simulated();
        w.sim().hold_elsewhere(true);

        assert_eq!(
            w.watch.open(w.limits).err(),
            Some(WatchError::HeldElsewhere)
        );

        w.sim().hold_elsewhere(false);
        assert!(w.watch.open(w.limits).is_ok());
    }

    #[test]
    fn only_one_session_holds_the_watch_at_a_time() {
        let w = simulated();
        let first = w.open();

        assert_eq!(
            w.watch.open(w.limits).err(),
            Some(WatchError::HeldElsewhere)
        );

        drop(first);
        assert!(w.watch.open(w.limits).is_ok());
    }

    #[test]
    fn unplugged_part_way_through_a_send_the_send_fails_and_the_watch_is_gone() {
        let w = simulated();
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        w.sim().unplug_after_bytes(3000);

        let sent = session.send(
            music,
            "half.mp3",
            10_000,
            &mut &data(10_000)[..],
            &Stop::new(),
        );

        assert_eq!(sent, Err(WatchError::Unplugged));
        assert_eq!(w.watch.open(w.limits).err(), Some(WatchError::NoWatch));
        w.sim().plug_in();
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let listed = session.list(music, &Stop::new()).unwrap();
        // The watch may keep a partial file, never the whole one.
        assert!(
            listed
                .iter()
                .all(|o| o.name != "half.mp3" || o.size < 10_000),
            "{listed:?}"
        );
    }

    /// Runs `op` and gives its result and how long it took.
    fn timed<T>(op: impl FnOnce() -> T) -> (T, Duration) {
        let start = Instant::now();
        let result = op();
        (result, start.elapsed())
    }

    #[test]
    fn a_watch_that_stops_answering_ends_each_operation_after_the_no_progress_limit() {
        let w = simulated();
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        w.sim().stop_answering(true);

        let (space, space_took) = timed(|| session.space(&Stop::new()));
        let (sent, send_took) =
            timed(|| session.send(music, "x.mp3", 10, &mut &data(10)[..], &Stop::new()));
        drop(session);
        let (opened, open_took) = timed(|| w.watch.open(w.limits).err());

        assert_eq!(space, Err(WatchError::NotAnswering));
        assert_eq!(sent, Err(WatchError::NotAnswering));
        assert_eq!(opened, Some(WatchError::NotAnswering));
        for took in [space_took, send_took, open_took] {
            // The limit is 200 ms in the tests.
            assert!(
                took >= Duration::from_millis(200),
                "gave up early: {took:?}"
            );
            assert!(took < Duration::from_secs(2), "waited too long: {took:?}");
        }
    }

    #[test]
    fn a_hung_operation_ends_soon_after_it_is_stopped() {
        let mut w = simulated();
        w.limits.no_progress = Duration::from_secs(30);
        let mut session = w.open();
        w.sim().stop_answering(true);
        let stop = Stop::new();
        let stopper = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            stopper.stop();
        });

        let (listed, took) = timed(|| session.list(Handle::TOP, &stop));

        assert_eq!(listed.err(), Some(WatchError::Stopped));
        assert!(took < Duration::from_secs(2), "took {took:?}");
    }

    #[test]
    fn a_silently_dropped_send_says_ok_but_the_file_is_not_there() {
        let w = simulated();
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        w.sim().drop_next_send();

        let dropped = session.send(music, "gone.mp3", 500, &mut &data(500)[..], &Stop::new());
        let kept = session.send(music, "kept.mp3", 500, &mut &data(500)[..], &Stop::new());

        assert!(dropped.is_ok(), "{dropped:?}");
        assert!(kept.is_ok(), "{kept:?}");
        let names: Vec<_> = session
            .list(music, &Stop::new())
            .unwrap()
            .into_iter()
            .map(|o| o.name)
            .collect();
        assert_eq!(names, ["kept.mp3"]);
    }

    #[test]
    fn held_sends_wait_until_they_are_let_go_however_long_that_takes() {
        let w = simulated();
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        w.sim().hold_sends(true);

        let sending = std::thread::spawn(move || {
            let sent = session.send(music, "held.mp3", 500, &mut &data(500)[..], &Stop::new());
            (sent, session)
        });
        // Longer than the no-progress limit of 200 ms: a held send is a slow
        // watch that still makes progress, not one that stopped answering.
        std::thread::sleep(Duration::from_millis(400));
        let waited = !sending.is_finished();
        w.sim().hold_sends(false);
        let (sent, mut session) = sending.join().unwrap();

        assert!(waited, "the send did not wait");
        assert!(sent.is_ok(), "{sent:?}");
        let listed = session.list(music, &Stop::new()).unwrap();
        assert_eq!((listed[0].name.as_str(), listed[0].size), ("held.mp3", 500));
    }

    #[test]
    fn a_cut_short_send_says_ok_but_keeps_only_the_bytes_it_was_given() {
        let w = simulated();
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        w.sim().cut_next_send(300);

        let cut = session.send(music, "cut.mp3", 500, &mut &data(500)[..], &Stop::new());
        let whole = session.send(music, "whole.mp3", 500, &mut &data(500)[..], &Stop::new());

        assert!(cut.is_ok(), "{cut:?}");
        assert!(whole.is_ok(), "{whole:?}");
        let sizes: Vec<_> = session
            .list(music, &Stop::new())
            .unwrap()
            .into_iter()
            .map(|o| (o.name, o.size))
            .collect();
        assert_eq!(
            sizes,
            [("cut.mp3".to_string(), 300), ("whole.mp3".to_string(), 500)]
        );
    }

    #[test]
    fn by_default_a_send_under_a_deleted_name_is_dropped_silently() {
        let w = simulated();
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let first = session
            .send(music, "again.mp3", 500, &mut &data(500)[..], &Stop::new())
            .unwrap();
        session.delete(first, &Stop::new()).unwrap();

        let resent = session.send(music, "again.mp3", 500, &mut &data(500)[..], &Stop::new());
        let other_case = session.send(music, "AGAIN.mp3", 500, &mut &data(500)[..], &Stop::new());

        assert!(resent.is_ok(), "{resent:?}");
        assert!(other_case.is_ok(), "{other_case:?}");
        assert_eq!(session.list(music, &Stop::new()).unwrap(), []);
    }

    #[test]
    fn with_the_reused_name_quirk_off_a_deleted_name_can_be_used_again() {
        let w = simulated();
        w.sim().drop_reused_names(false);
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let first = session
            .send(music, "again.mp3", 500, &mut &data(500)[..], &Stop::new())
            .unwrap();
        session.delete(first, &Stop::new()).unwrap();

        session
            .send(music, "again.mp3", 400, &mut &data(400)[..], &Stop::new())
            .unwrap();

        let listed = session.list(music, &Stop::new()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(
            (listed[0].name.as_str(), listed[0].size),
            ("again.mp3", 400)
        );
    }

    #[test]
    fn the_garmin_folder_holds_an_identity_file_with_fake_sentinel_text() {
        let w = simulated();
        let mut session = w.open();
        let garmin = top_folder(session.as_mut(), "GARMIN");
        let listed = session.list(garmin, &Stop::new()).unwrap();
        let identity = listed
            .iter()
            .find(|o| o.name == "GarminDevice.xml")
            .expect("an identity file");

        let mut content = Vec::new();
        session
            .read(identity.handle, &mut content, &Stop::new())
            .unwrap();

        let content = String::from_utf8(content).unwrap();
        assert!(
            content.contains(SimulatedWatch::IDENTITY_SENTINEL),
            "{content}"
        );
        assert!(SimulatedWatch::IDENTITY_SENTINEL.contains("NOT-A-REAL"));
    }
}

/// Runs each contract test against a fresh watch from `$get`.
macro_rules! contract_suite {
    ($module:ident, $get:expr, [$($test:ident),* $(,)?]) => {
        mod $module {
            $(
                #[test]
                fn $test() {
                    super::contract::$test(&$get);
                }
            )*
        }
    };
}

contract_suite!(
    simulated,
    crate::common::watch::simulated(),
    [
        the_top_holds_the_music_podcasts_and_audiobooks_folders,
        a_sent_file_is_listed_in_its_folder_with_its_size,
        a_send_onto_an_existing_name_is_refused_and_the_file_stays,
        a_sent_file_reads_back_byte_for_byte,
        a_deleted_file_is_gone,
        a_folder_made_by_name_holds_files_and_is_deleted_only_when_empty,
        a_name_that_is_a_path_or_empty_is_refused,
        a_send_bigger_than_the_free_space_is_refused_and_leaves_nothing,
    ]
);
