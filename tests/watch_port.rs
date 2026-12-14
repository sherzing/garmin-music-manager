//! Tests at the watch port seam. The contract suite takes a way to get a
//! watch, so the same tests run against the simulated watch, against the real
//! watch's MTP code over mtp-rs's virtual device, and against the real watch
//! when `GMM_REAL_WATCH=1` (run those with `--test-threads=1`; they take turns
//! anyway). The fault switches can only be thrown on a simulated watch.

mod common;

use std::collections::HashSet;

use common::watch::{
    TestTracks, WatchUnderTest, data, m4b, mp3, send_list, top_folder, unique_name,
};
use garmin_music_manager::watch::simulated::SimulatedWatch;
use garmin_music_manager::watch::{
    AudioFiles, Handle, Object, ObjectTags, Refusal, Session, Stop, WatchError, WatchPlaylist,
    audio_files,
};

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
        let sent = mp3(5000);
        let size = sent.len() as u64;

        let handle = session
            .send(music, &name, size, &mut &sent[..], &Stop::new())
            .unwrap();

        let listed = session.list(music, &Stop::new()).unwrap();
        let file = listed.iter().find(|o| o.name == name).expect("listed");
        assert_eq!(
            (file.handle, file.size, file.is_folder),
            (handle, size, false)
        );
        session.delete(handle, &Stop::new()).unwrap();
    }

    pub fn a_send_onto_an_existing_name_is_refused_and_the_file_stays(w: &WatchUnderTest) {
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let name = unique_name("mp3");
        let first = mp3(5000);
        session
            .send(
                music,
                &name,
                first.len() as u64,
                &mut &first[..],
                &Stop::new(),
            )
            .unwrap();

        let again = session.send(music, &name, 3000, &mut &[7u8; 3000][..], &Stop::new());

        assert_eq!(again, Err(WatchError::Refused(Refusal::AlreadyThere)));
        let listed = session.list(music, &Stop::new()).unwrap();
        let same_name: Vec<_> = listed.iter().filter(|o| o.name == name).collect();
        assert_eq!(same_name.len(), 1);
        assert_eq!(same_name[0].size, first.len() as u64);
        let mut back = Vec::new();
        session
            .read(same_name[0].handle, &mut back, &Stop::new())
            .unwrap();
        assert!(back == first, "the file on the watch changed");
        session.delete(same_name[0].handle, &Stop::new()).unwrap();
    }

    pub fn a_sent_file_reads_back_byte_for_byte(w: &WatchUnderTest) {
        let mut session = w.open();
        let podcasts = top_folder(session.as_mut(), "Podcasts");
        let name = unique_name("mp3");
        let sent = mp3(200_000);
        let handle = session
            .send(
                podcasts,
                &name,
                sent.len() as u64,
                &mut &sent[..],
                &Stop::new(),
            )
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
        let book = m4b();
        let handle = session
            .send(
                audiobooks,
                &name,
                book.len() as u64,
                &mut &book[..],
                &Stop::new(),
            )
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
        let track = mp3(100);
        let file = session
            .send(
                folder,
                "track.mp3",
                track.len() as u64,
                &mut &track[..],
                &Stop::new(),
            )
            .unwrap();

        let listed = session.list(music, &Stop::new()).unwrap();
        let made = listed.iter().find(|o| o.name == name).expect("listed");
        assert_eq!((made.handle, made.is_folder), (folder, true));
        let inside = session.list(folder, &Stop::new()).unwrap();
        assert_eq!(inside.len(), 1);
        assert_eq!(
            (inside[0].name.as_str(), inside[0].size),
            ("track.mp3", track.len() as u64)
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

    pub fn a_name_in_another_case_is_the_same_name(w: &WatchUnderTest) {
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let name = unique_name("mp3");
        let audio = mp3(500);
        let handle = session
            .send(
                music,
                &name,
                audio.len() as u64,
                &mut &audio[..],
                &Stop::new(),
            )
            .unwrap();
        let shouted = name.to_uppercase();

        let sent = session.send(music, &shouted, 300, &mut &[7u8; 300][..], &Stop::new());
        let folder = session.create_folder(music, &shouted, &Stop::new());

        assert_eq!(sent, Err(WatchError::Refused(Refusal::AlreadyThere)));
        assert_eq!(folder, Err(WatchError::Refused(Refusal::AlreadyThere)));
        let listed = session.list(music, &Stop::new()).unwrap();
        let same: Vec<_> = listed
            .iter()
            .filter(|o| o.name.to_lowercase() == name)
            .collect();
        assert_eq!(same.len(), 1, "{same:?}");
        assert_eq!((same[0].handle, same[0].size), (handle, audio.len() as u64));
        session.delete(handle, &Stop::new()).unwrap();
    }

    /// The list on the watch at `path`, from a listing.
    fn playlist_at<'a>(listing: &'a AudioFiles, path: &str) -> &'a WatchPlaylist {
        listing
            .playlists
            .iter()
            .find(|p| p.path == path)
            .unwrap_or_else(|| panic!("no playlist {path} in {:?}", listing.playlists))
    }

    /// The paths of the audio files listed in `folder` (from the top).
    fn files_in<'a>(listing: &'a AudioFiles, folder: &str) -> Vec<&'a str> {
        listing
            .files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|p| p.starts_with(&format!("{folder}/")))
            .collect()
    }

    pub fn a_list_naming_three_tracks_is_a_playlist_of_them_in_its_order_and_each_track_once(
        w: &WatchUnderTest,
    ) {
        let mut session = w.open();
        let tracks = TestTracks::send(session.as_mut(), 3);
        let list = unique_name("m3u8");
        let order = [tracks.path(2), tracks.path(0), tracks.path(1)];
        let sent = send_list(session.as_mut(), tracks.music, &list, &order, "\n");

        let listing = w.steady_listing(session.as_mut());
        let again = audio_files(session.as_mut(), &Stop::new()).unwrap();

        let mut each_once = [tracks.path(0), tracks.path(1), tracks.path(2)];
        each_once.sort();
        assert_eq!(
            files_in(&listing, &format!("Music/{}", tracks.folder_name)),
            each_once
        );
        let playlist = playlist_at(&listing, &format!("Music/{list}"));
        assert_eq!(playlist.name, list.trim_end_matches(".m3u8"));
        assert!(playlist.content.readable, "{playlist:?}");
        assert_eq!(playlist.content.tracks, order);
        assert_eq!(playlist.content.not_found, Vec::<String>::new());
        assert_eq!(
            playlist_at(&again, &format!("Music/{list}")).content.tracks,
            order,
            "read again"
        );
        session.delete(sent, &Stop::new()).unwrap();
        tracks.remove(session.as_mut());
    }

    pub fn a_list_deleted_and_sent_again_under_its_name_has_the_new_order(w: &WatchUnderTest) {
        let mut session = w.open();
        let tracks = TestTracks::send(session.as_mut(), 3);
        let list = unique_name("m3u8");
        let first = [tracks.path(0), tracks.path(1), tracks.path(2)];
        let sent = send_list(session.as_mut(), tracks.music, &list, &first, "\n");
        w.steady_listing(session.as_mut());
        session.delete(sent, &Stop::new()).unwrap();

        let new_order = [tracks.path(1), tracks.path(2), tracks.path(0)];
        let sent = send_list(session.as_mut(), tracks.music, &list, &new_order, "\r\n");
        let listing = w.steady_listing(session.as_mut());

        let playlist = playlist_at(&listing, &format!("Music/{list}"));
        assert_eq!(playlist.content.tracks, new_order);
        session.delete(sent, &Stop::new()).unwrap();
        tracks.remove(session.as_mut());
    }
}

/// What the real watch's MTP code keeps beyond the contract, checked over the
/// virtual device and on the real watch.
mod mtp_contract {
    use super::*;

    pub fn while_a_session_lives_the_watch_cannot_be_opened_again_and_a_drop_lets_go(
        w: &WatchUnderTest,
    ) {
        let first = w.open();

        assert_eq!(
            w.watch.open(w.limits).err(),
            Some(WatchError::HeldElsewhere)
        );

        drop(first);
        let mut again = w.open();
        assert!(again.space(&Stop::new()).is_ok());
    }

    pub fn the_name_is_the_model_and_never_the_serial_number(w: &WatchUnderTest) {
        let session = w.open();

        let name = session.name();

        assert!(!name.trim().is_empty());
        if let Some(serial) = w.serial.as_deref().filter(|s| !s.is_empty()) {
            // The name only: the serial number stays out of the output.
            assert!(!name.contains(serial), "the name {name:?} holds the serial");
        }
    }

    pub fn the_space_has_a_capacity_and_free_bytes_within_it(w: &WatchUnderTest) {
        let mut session = w.open();

        let space = session.space(&Stop::new()).unwrap();

        assert!(space.capacity > 0, "{space:?}");
        assert!(space.free <= space.capacity, "{space:?}");
    }

    pub fn the_garmin_folder_is_never_listed_or_deleted(w: &WatchUnderTest) {
        let mut session = w.open();
        let garmin = top_folder(session.as_mut(), "GARMIN");

        let listed = session.list(garmin, &Stop::new());
        let deleted = session.delete(garmin, &Stop::new());

        assert!(
            matches!(listed, Err(WatchError::Refused(_))),
            "listed: {:?}",
            listed.map(|l| l.len())
        );
        assert!(
            matches!(deleted, Err(WatchError::Refused(_))),
            "{deleted:?}"
        );
    }

    pub fn a_send_stopped_part_way_leaves_nothing_and_the_session_goes_on(w: &WatchUnderTest) {
        let mut session = w.open();
        let podcasts = top_folder(session.as_mut(), "Podcasts");
        let name = unique_name("mp3");
        let audio = mp3(3 * 1024 * 1024);
        let size = audio.len();
        let stop = Stop::new();
        let mut data = StopAfter {
            data: audio,
            at: 0,
            stop_at: 1024 * 1024,
            stop: stop.clone(),
        };

        let sent = session.send(podcasts, &name, size as u64, &mut data, &stop);

        assert_eq!(sent, Err(WatchError::Stopped));
        let listed = session.list(podcasts, &Stop::new()).unwrap();
        assert!(
            listed.iter().all(|o| o.name != name),
            "left on the watch: {:?}",
            listed.iter().find(|o| o.name == name)
        );
    }

    pub fn a_stopped_operation_does_not_start(w: &WatchUnderTest) {
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let name = unique_name("mp3");
        let stop = Stop::new();
        stop.stop();

        let sent = session.send(music, &name, 10, &mut &data(10)[..], &stop);
        let listed = session.list(music, &stop);

        assert_eq!(sent, Err(WatchError::Stopped));
        assert_eq!(listed.err(), Some(WatchError::Stopped));
        let listed = session.list(music, &Stop::new()).unwrap();
        assert!(listed.iter().all(|o| o.name != name), "sent anyway");
    }

    /// Test data that pulls a stop once `stop_at` bytes are read.
    struct StopAfter {
        data: Vec<u8>,
        at: usize,
        stop_at: usize,
        stop: Stop,
    }

    impl std::io::Read for StopAfter {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = buf.len().min(self.data.len() - self.at);
            buf[..n].copy_from_slice(&self.data[self.at..self.at + n]);
            self.at += n;
            if self.at >= self.stop_at {
                self.stop.stop();
            }
            Ok(n)
        }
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

    /// Found on the real watch: listing one folder below `Music` failed with
    /// a general error, and that blanked everything else on the watch.
    #[test]
    fn a_folder_the_watch_cannot_list_is_skipped_and_named_and_the_rest_is_read() {
        let w = simulated();
        w.put_foreign_fixture("Music/Band/First Light/morning.mp3", "morning.mp3");
        w.put_foreign_fixture("Music/Broken/rain.mp3", "rain.mp3");
        w.put_foreign_fixture("Podcasts/Show/episode.mp3", "episode.mp3");
        w.put_foreign_fixture("Audiobooks/Book/book.m4b", "book.m4b");
        w.sim().refuse_to_list("Music/Broken");
        w.sim().refuse_to_list("Podcasts");
        let mut session = w.open();

        let walked = audio_files(session.as_mut(), &Stop::new()).unwrap();

        let paths: Vec<&str> = walked.files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "Audiobooks/Book/book.m4b",
                "Music/Band/First Light/morning.mp3"
            ]
        );
        assert_eq!(walked.unreadable_folders, ["Music/Broken", "Podcasts"]);
    }

    #[test]
    fn a_folder_the_watch_cannot_list_is_refused_with_a_general_error() {
        let w = simulated();
        w.put_foreign_fixture("Music/Broken/rain.mp3", "rain.mp3");
        w.sim().refuse_to_list("music/broken");
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let broken = session.list(music, &Stop::new()).unwrap()[0].handle;

        let listed = session.list(broken, &Stop::new());

        assert_eq!(
            listed,
            Err(WatchError::Refused(Refusal::Other("general error".into())))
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
    fn a_connection_broken_for_a_moment_cuts_the_session_and_the_watch_opens_again_at_once() {
        let w = simulated();
        let mut session = w.open();

        w.sim().break_the_connection();

        assert_eq!(session.space(&Stop::new()), Err(WatchError::Unplugged));
        assert!(w.watch.open(w.limits).is_ok(), "the watch is there again");
    }

    #[test]
    fn the_first_open_after_a_break_can_be_refused_and_the_next_one_works() {
        let w = simulated();
        w.sim().refuse_the_first_open_after_a_break();
        let session = w.open();

        w.sim().break_the_connection();
        drop(session);

        assert!(matches!(
            w.watch.open(w.limits).err(),
            Some(WatchError::Refused(_))
        ));
        assert!(w.watch.open(w.limits).is_ok(), "the next open works");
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
    fn a_watch_not_offering_its_storage_cannot_be_opened_until_it_is_woken() {
        let w = simulated();
        w.sim().not_offering_until_woken();

        assert_eq!(w.watch.open(w.limits).err(), Some(WatchError::NotOffering));
        assert_eq!(w.watch.open(w.limits).err(), Some(WatchError::NotOffering));

        assert_eq!(w.watch.wake(), Ok(()));
        assert!(w.watch.open(w.limits).is_ok());
    }

    #[test]
    fn a_wake_that_fails_says_why_and_leaves_the_watch_not_offering() {
        let w = simulated();
        w.sim().not_offering_until_woken();
        w.sim().fail_wakes(true);

        assert_eq!(
            w.watch.wake(),
            Err("the simulated watch refused the reset".to_string())
        );
        assert_eq!(w.watch.open(w.limits).err(), Some(WatchError::NotOffering));

        w.sim().fail_wakes(false);
        assert_eq!(w.watch.wake(), Ok(()));
        assert!(w.watch.open(w.limits).is_ok());
    }

    #[test]
    fn a_watch_that_stays_not_offering_cannot_be_opened_after_a_wake_until_it_offers_by_itself() {
        let w = simulated();
        w.sim().not_offering_even_when_woken();

        assert_eq!(w.watch.wake(), Ok(()));
        assert_eq!(w.watch.open(w.limits).err(), Some(WatchError::NotOffering));

        // As on macOS, a few seconds after plugging in.
        w.sim().start_offering();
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
    fn connections_broken_part_way_through_sends_cut_each_send_and_the_watch_is_back_at_once() {
        let w = simulated();
        w.sim().break_the_connection_after_bytes(&[3000, 1000]);

        let mut sends = Vec::new();
        for name in ["one.mp3", "two.mp3", "three.mp3"] {
            let mut session = w.open();
            let music = top_folder(session.as_mut(), "Music");
            sends.push(
                session
                    .send(music, name, 10_000, &mut &data(10_000)[..], &Stop::new())
                    .map(|_| ()),
            );
        }

        assert_eq!(
            sends,
            [
                Err(WatchError::Unplugged),
                Err(WatchError::Unplugged),
                Ok(())
            ]
        );
        let size = |name: &str| {
            std::fs::metadata(w.sim().folder().join("Music").join(name))
                .unwrap()
                .len()
        };
        assert_eq!(
            (size("one.mp3"), size("two.mp3"), size("three.mp3")),
            (3000, 1000, 10_000)
        );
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

    /// Reads the file at `handle` as text.
    fn read_text(session: &mut dyn Session, handle: Handle) -> String {
        let mut bytes = Vec::new();
        session.read(handle, &mut bytes, &Stop::new()).unwrap();
        String::from_utf8(bytes).unwrap()
    }

    /// The listing of `folder` entry named `name`.
    fn listed(session: &mut dyn Session, folder: Handle, name: &str) -> Object {
        session
            .list(folder, &Stop::new())
            .unwrap()
            .into_iter()
            .find(|o| o.name == name)
            .unwrap_or_else(|| panic!("{name} not listed"))
    }

    #[test]
    fn a_sent_list_reads_as_sent_once_then_in_the_watchs_own_form_with_its_new_size() {
        let w = simulated();
        w.put_foreign_fixture("Music/Band/Album/01 Intro.mp3", "morning.mp3");
        w.put_foreign_fixture("Music/Band/Album/02 Rain.mp3", "rain.mp3");
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let sent = "#EXTM3U\nBand/Album/02 Rain.mp3\nMusic/Band/Album/01 Intro.mp3\n";
        let list = session
            .send(
                music,
                "Run.m3u8",
                sent.len() as u64,
                &mut sent.as_bytes(),
                &Stop::new(),
            )
            .unwrap();

        let first = read_text(session.as_mut(), list);
        let size_after_first = listed(session.as_mut(), music, "Run.m3u8").size;
        let second = read_text(session.as_mut(), list);
        let third = read_text(session.as_mut(), list);

        assert_eq!(first, sent);
        assert_eq!(size_after_first, sent.len() as u64);
        let watch_form = "0:/MUSIC/BAND/ALBUM/02 RAIN.MP3\r\n0:/MUSIC/BAND/ALBUM/01 INTRO.MP3\r\n";
        assert_eq!(second, watch_form);
        assert_eq!(third, watch_form);
        assert_eq!(
            listed(session.as_mut(), music, "Run.m3u8").size,
            watch_form.len() as u64
        );
    }

    /// Sends `text` as the file `name` into the music folder.
    fn send_text(session: &mut dyn Session, name: &str, text: &str) -> Handle {
        let music = top_folder(session, "Music");
        session
            .send(
                music,
                name,
                text.len() as u64,
                &mut text.as_bytes(),
                &Stop::new(),
            )
            .unwrap()
    }

    /// The only playlist in a listing of the watch.
    fn the_playlist(session: &mut dyn Session) -> WatchPlaylist {
        let listing = audio_files(session, &Stop::new()).unwrap();
        assert_eq!(listing.playlists.len(), 1, "{:?}", listing.playlists);
        listing.playlists[0].clone()
    }

    #[test]
    fn an_entry_whose_file_is_not_on_the_watch_is_kept_apart_and_gone_after_the_rewrite() {
        let w = simulated();
        w.put_foreign_fixture("Music/Band/one.mp3", "morning.mp3");
        w.put_foreign_fixture("Music/Band/two.mp3", "rain.mp3");
        let mut session = w.open();
        send_text(
            session.as_mut(),
            "Mix.m3u",
            "Music/Band/two.mp3\nMusic/Band/missing.mp3\nMusic/Band/one.mp3\n",
        );

        let before = the_playlist(session.as_mut());
        let after = the_playlist(session.as_mut());

        assert_eq!(
            before.content.tracks,
            ["Music/Band/two.mp3", "Music/Band/one.mp3"]
        );
        assert_eq!(before.content.not_found, ["Music/Band/missing.mp3"]);
        assert_eq!(
            after.content.tracks,
            ["Music/Band/two.mp3", "Music/Band/one.mp3"]
        );
        assert_eq!(after.content.not_found, Vec::<String>::new());
        assert!(after.content.readable);
        assert_eq!(after.name, "Mix");
    }

    /// How many times each name is listed in the folder at `path` (from the
    /// top), and under how many handles in all.
    fn listed_names(session: &mut dyn Session, path: &str) -> (Vec<(String, usize)>, usize) {
        let mut folder = Handle::TOP;
        for part in path.split('/') {
            folder = session
                .list(folder, &Stop::new())
                .unwrap()
                .into_iter()
                .find(|o| o.name == part)
                .unwrap()
                .handle;
        }
        let listed = session.list(folder, &Stop::new()).unwrap();
        let handles: HashSet<Handle> = listed.iter().map(|o| o.handle).collect();
        let mut counts: Vec<(String, usize)> = Vec::new();
        for object in &listed {
            match counts.iter_mut().find(|(n, _)| *n == object.name) {
                Some((_, n)) => *n += 1,
                None => counts.push((object.name.clone(), 1)),
            }
        }
        (counts, handles.len())
    }

    #[test]
    fn a_track_a_list_names_gets_a_second_handle_and_is_still_one_audio_file() {
        let w = simulated();
        w.put_foreign_fixture("Music/Band/a.mp3", "morning.mp3");
        w.put_foreign_fixture("Music/Band/b.mp3", "rain.mp3");
        w.put_foreign_fixture("Music/Band/c.mp3", "evening.mp3");
        let mut session = w.open();
        let free_before = session.space(&Stop::new()).unwrap().free;

        send_text(
            session.as_mut(),
            "One.m3u8",
            "Music/Band/a.mp3\nMusic/Band/b.mp3\n",
        );
        send_text(session.as_mut(), "Two.m3u8", "Music/Band/b.mp3\n");

        let (names, handles) = listed_names(session.as_mut(), "Music/Band");
        assert_eq!(
            names,
            [
                ("a.mp3".to_string(), 2),
                ("b.mp3".to_string(), 2),
                ("c.mp3".to_string(), 1)
            ],
            "a and b under a second handle each, c once"
        );
        assert_eq!(handles, 5);
        let walked = audio_files(session.as_mut(), &Stop::new()).unwrap();
        let files: Vec<(&str, u64)> = walked
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.size))
            .collect();
        assert_eq!(
            files,
            [
                ("Music/Band/a.mp3", 1472),
                ("Music/Band/b.mp3", 1467),
                ("Music/Band/c.mp3", 1472)
            ]
        );
        // One file under two handles takes its space once.
        let lists = (walked.playlists.iter()).map(|p| p.size).sum::<u64>();
        assert_eq!(
            free_before - session.space(&Stop::new()).unwrap().free,
            lists
        );
    }

    #[test]
    fn a_read_that_breaks_off_during_the_rewrite_lists_the_list_as_not_readable_once() {
        let w = simulated();
        w.put_foreign_fixture("Music/Band/a.mp3", "morning.mp3");
        let mut session = w.open();
        send_text(session.as_mut(), "One.m3u8", "Music/Band/a.mp3\n");
        w.sim().break_off_a_read_during_the_rewrite();

        let listings: Vec<(bool, Vec<String>)> = (0..3)
            .map(|_| {
                let p = the_playlist(session.as_mut());
                (p.content.readable, p.content.tracks)
            })
            .collect();

        let a = || vec!["Music/Band/a.mp3".to_string()];
        assert_eq!(listings, [(true, a()), (false, vec![]), (true, a())]);
        let mut back = Vec::new();
        let music = top_folder(session.as_mut(), "Music");
        let list = listed(session.as_mut(), music, "One.m3u8");
        session.read(list.handle, &mut back, &Stop::new()).unwrap();
        assert_eq!(back, b"0:/MUSIC/BAND/A.MP3\r\n", "the session went on");
    }

    #[test]
    fn a_rewrite_put_off_by_three_reads_gives_the_bytes_as_sent_four_times_then_the_watchs_form() {
        let w = simulated();
        w.put_foreign_fixture("Music/Band/a.mp3", "morning.mp3");
        w.sim().put_off_list_rewrites(3);
        let mut session = w.open();
        send_text(session.as_mut(), "One.m3u8", "Music/Band/a.mp3\n");
        let music = top_folder(session.as_mut(), "Music");
        let list = listed(session.as_mut(), music, "One.m3u8");

        let reads: Vec<Vec<u8>> = (0..6)
            .map(|_| {
                let mut back = Vec::new();
                session.read(list.handle, &mut back, &Stop::new()).unwrap();
                back
            })
            .collect();

        let sent = b"Music/Band/a.mp3\n".to_vec();
        let rewritten = b"0:/MUSIC/BAND/A.MP3\r\n".to_vec();
        assert_eq!(
            reads,
            [
                sent.clone(),
                sent.clone(),
                sent.clone(),
                sent,
                rewritten.clone(),
                rewritten
            ]
        );
    }

    #[test]
    fn a_list_that_is_never_readable_is_listed_as_such_and_the_rest_is_read() {
        let w = simulated();
        w.put_foreign_fixture("Music/Band/a.mp3", "morning.mp3");
        w.sim().refuse_to_read_lists(true);
        let mut session = w.open();
        send_text(session.as_mut(), "One.m3u8", "Music/Band/a.mp3\n");

        let listings: Vec<AudioFiles> = (0..3)
            .map(|_| audio_files(session.as_mut(), &Stop::new()).unwrap())
            .collect();

        for listing in &listings {
            assert_eq!(listing.files.len(), 1);
            let list = &listing.playlists[0];
            assert_eq!(
                (list.path.as_str(), &list.content),
                ("Music/One.m3u8", &Default::default()),
                "listed, not readable, no tracks"
            );
        }
        w.sim().refuse_to_read_lists(false);
        assert_eq!(
            the_playlist(session.as_mut()).content.tracks,
            ["Music/Band/a.mp3"]
        );
    }

    #[test]
    fn a_list_below_the_music_folder_matches_paths_relative_to_its_folder_in_any_form() {
        let w = simulated();
        w.put_foreign_fixture("Music/Band/Album/a.mp3", "morning.mp3");
        w.put_foreign_fixture("Music/Lists/near.mp3", "rain.mp3");
        w.put_foreign_fixture("Podcasts/Show/episode.mp3", "episode.mp3");
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let lists = session
            .list(music, &Stop::new())
            .unwrap()
            .into_iter()
            .find(|o| o.name == "Lists")
            .unwrap()
            .handle;
        let sent = "\u{FEFF}#EXTM3U\r\n#EXTINF:1,Near\r\nNEAR.MP3\r\n\r\n\
                    ..\\Band\\Album\\A.mp3\r\n./near.mp3\r\n/music/band/album/a.mp3\r\n";
        session
            .send(
                lists,
                "Mixed.M3U",
                sent.len() as u64,
                &mut sent.as_bytes(),
                &Stop::new(),
            )
            .unwrap();
        w.put_foreign("Podcasts/Show/ignored.m3u8", b"episode.mp3\n");

        let before = audio_files(session.as_mut(), &Stop::new()).unwrap();
        let after = w.steady_listing(session.as_mut());

        let expected = [
            "Music/Lists/near.mp3",
            "Music/Band/Album/a.mp3",
            "Music/Lists/near.mp3",
            "Music/Band/Album/a.mp3",
        ];
        for listing in [before, after] {
            assert_eq!(listing.playlists.len(), 1, "only lists in Music count");
            let list = &listing.playlists[0];
            assert_eq!(
                (list.path.as_str(), list.name.as_str()),
                ("Music/Lists/Mixed.M3U", "Mixed")
            );
            assert_eq!(list.content.tracks, expected);
            assert_eq!(list.content.not_found, Vec::<String>::new());
        }
    }

    #[test]
    fn names_with_spaces_signs_brackets_commas_non_ascii_letters_and_120_characters_still_match_after_the_rewrite()
     {
        let long = format!("{}.mp3", &"Long name ".repeat(12)[..116]);
        assert_eq!(long.chars().count(), 120);
        let names = [
            "Rock & Roll.mp3".to_string(),
            "Don't Stop.mp3".to_string(),
            "No. #1 (Live) [Remastered], Pt. 2.mp3".to_string(),
            "Björk – Çava.mp3".to_string(),
            long,
        ];
        let w = simulated();
        for name in &names {
            w.put_foreign_fixture(&format!("Music/Sœur & Frère/{name}"), "morning.mp3");
        }
        let mut session = w.open();
        let paths: Vec<String> = names
            .iter()
            .rev()
            .map(|n| format!("Music/Sœur & Frère/{n}"))
            .collect();
        let list = send_text(session.as_mut(), "Names.m3u8", &(paths.join("\n") + "\n"));

        let after = w.steady_listing(session.as_mut());

        assert_eq!(after.playlists[0].content.tracks, paths);
        assert_eq!(after.playlists[0].content.not_found, Vec::<String>::new());
        let mut back = Vec::new();
        session.read(list, &mut back, &Stop::new()).unwrap();
        let back = String::from_utf8(back).unwrap();
        assert!(
            back.contains("0:/MUSIC/SœUR & FRèRE/BJöRK – ÇAVA.MP3\r\n"),
            "ASCII letters in capitals, others as sent: {back}"
        );
    }

    #[test]
    fn a_list_bigger_than_a_mebibyte_is_listed_as_not_readable() {
        let w = simulated();
        w.put_foreign_fixture("Music/Band/a.mp3", "morning.mp3");
        let line = "Music/Band/a.mp3\n";
        let fits = line.repeat(1024 * 1024 / line.len());
        let mut too_big = fits.clone();
        too_big.push_str(&"#".repeat(1024 * 1024 - fits.len()));
        too_big.push('\n');
        assert_eq!(too_big.len(), 1024 * 1024 + 1);
        w.put_foreign("Music/Big.m3u8", too_big.as_bytes());
        w.put_foreign("Music/Fits.m3u8", fits.as_bytes());
        let mut session = w.open();

        let walked = audio_files(session.as_mut(), &Stop::new()).unwrap();

        let lists: Vec<(&str, bool, usize)> = walked
            .playlists
            .iter()
            .map(|p| (p.name.as_str(), p.content.readable, p.content.tracks.len()))
            .collect();
        assert_eq!(lists, [("Big", false, 0), ("Fits", true, 61680)]);
        assert_eq!(walked.files.len(), 1);
    }

    #[test]
    fn the_second_handles_are_gone_once_the_watch_is_plugged_in_anew() {
        let w = simulated();
        w.put_foreign_fixture("Music/Band/a.mp3", "morning.mp3");
        let mut session = w.open();
        send_text(session.as_mut(), "One.m3u8", "Music/Band/a.mp3\n");
        drop(session);
        let mut reopened = w.open();
        let while_plugged_in = listed_names(reopened.as_mut(), "Music/Band").0;
        drop(reopened);

        w.sim().unplug();
        w.sim().plug_in();
        let mut session = w.open();

        assert_eq!(while_plugged_in, [("a.mp3".to_string(), 2)]);
        assert_eq!(
            listed_names(session.as_mut(), "Music/Band").0,
            [("a.mp3".to_string(), 1)]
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

/// The real watch's MTP code over mtp-rs's virtual device, for what only a
/// fake device can show.
mod mtp_virtual_only {
    use super::*;
    use common::watch::virtual_mtp_with;
    use garmin_music_manager::watch::mtp::MtpWatch;
    use garmin_music_manager::watch::{Limits, Watch};
    use std::time::{Duration, Instant};

    fn failing_to_open(error: fn() -> mtp_rs::Error) -> MtpWatch {
        MtpWatch::opening_with(move |_| Box::pin(async move { Err(error()) }))
    }

    #[test]
    fn no_device_is_no_watch_and_the_next_look_says_so_again() {
        let watch = failing_to_open(|| mtp_rs::Error::NoDevice);

        assert_eq!(
            watch.open(Limits::default()).err(),
            Some(WatchError::NoWatch)
        );
        assert_eq!(
            watch.open(Limits::default()).err(),
            Some(WatchError::NoWatch)
        );
    }

    #[test]
    fn a_device_gone_while_opening_is_no_watch() {
        let watch = failing_to_open(|| mtp_rs::Error::Disconnected);

        assert_eq!(
            watch.open(Limits::default()).err(),
            Some(WatchError::NoWatch)
        );
    }

    #[test]
    fn a_device_held_exclusively_is_held_elsewhere() {
        let watch = failing_to_open(|| mtp_rs::Error::ExclusiveAccess);

        assert_eq!(
            watch.open(Limits::default()).err(),
            Some(WatchError::HeldElsewhere)
        );
    }

    #[test]
    fn a_file_the_watch_will_not_describe_is_not_found() {
        // The real watch answers GeneralError for a handle it does not know.
        let serial = format!("{}-undescribed", common::watch::VIRTUAL_SERIAL);
        let w = virtual_mtp_with(|c| c.serial = serial.clone());
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let handle = session
            .send(music, "song.mp3", 100, &mut &data(100)[..], &Stop::new())
            .unwrap();
        let object = mtp_rs::ObjectHandle(u64::from(handle.0));
        assert!(mtp_rs::virtual_device::force_object_info_error(
            &serial, object, None
        ));

        let read = session.read(handle, &mut Vec::new(), &Stop::new());
        let deleted = session.delete(handle, &Stop::new());

        assert_eq!(read, Err(WatchError::Refused(Refusal::NotFound)));
        assert_eq!(deleted, Err(WatchError::Refused(Refusal::NotFound)));
    }

    /// On the real watch a read of a list in the two seconds the watch
    /// rewrites it can break off; the session goes on afterwards.
    #[test]
    fn a_list_whose_read_breaks_off_is_not_readable_and_the_session_goes_on() {
        let serial = format!("{}-broken-read", common::watch::VIRTUAL_SERIAL);
        let w = virtual_mtp_with(|c| c.serial = serial.clone());
        let mut session = w.open();
        let tracks = TestTracks::send(session.as_mut(), 1);
        let lines = [tracks.path(0)];
        common::watch::send_list(session.as_mut(), tracks.music, "Run.m3u8", &lines, "\n");
        assert!(mtp_rs::virtual_device::force_partial_read_caps(
            &serial,
            vec![0]
        ));

        let broken = audio_files(session.as_mut(), &Stop::new());
        let next = audio_files(session.as_mut(), &Stop::new()).unwrap();

        let broken = broken.expect("the listing goes on");
        assert_eq!(broken.playlists[0].content, Default::default());
        assert_eq!(broken.files.len(), 1);
        assert_eq!(next.playlists[0].content.tracks, lines);
    }

    #[test]
    fn a_watch_that_takes_every_byte_but_never_answers_is_not_answering() {
        let mut w = virtual_mtp_with(|c| c.send_object_answer_delay = Duration::from_secs(10));
        w.limits.no_progress = Duration::from_millis(300);
        let mut session = w.open();
        let music = top_folder(session.as_mut(), "Music");
        let start = Instant::now();

        let sent = session.send(music, "late.mp3", 1000, &mut &data(1000)[..], &Stop::new());

        assert_eq!(sent, Err(WatchError::NotAnswering));
        let took = start.elapsed();
        assert!(
            took >= Duration::from_millis(300),
            "gave up early: {took:?}"
        );
        assert!(took < Duration::from_secs(5), "waited too long: {took:?}");
    }
}

/// What only the real watch can show: the OS lets one holder claim it.
mod real_watch_only {
    use super::*;
    use garmin_music_manager::watch::Watch;
    use garmin_music_manager::watch::mtp::MtpWatch;

    #[test]
    fn a_second_program_cannot_open_the_watch_until_the_first_session_is_dropped() {
        let Some(w) = common::watch::real_watch(
            "a_second_program_cannot_open_the_watch_until_the_first_session_is_dropped",
        ) else {
            return;
        };
        // A second adapter knows nothing of the first: only the OS refuses.
        let other = MtpWatch::new();
        let first = w.open();

        assert_eq!(other.open(w.limits).err(), Some(WatchError::HeldElsewhere));

        drop(first);
        let mut second = other
            .open(w.limits)
            .unwrap_or_else(|e| panic!("cannot open after the drop: {e}"));
        assert!(second.space(&Stop::new()).is_ok());
    }

    /// What the removal does (slice 03): a file deleted is gone from the
    /// listing and its space is back, in the watch's 32 KiB steps; the
    /// folder it leaves empty is deleted and gone too.
    #[test]
    fn a_deleted_file_frees_its_space_in_32_kib_steps_and_the_folder_it_left_empty_can_be_deleted()
    {
        let Some(w) = common::watch::real_watch(
            "a_deleted_file_frees_its_space_in_32_kib_steps_and_the_folder_it_left_empty_can_be_deleted",
        ) else {
            return;
        };
        let mut session = w.open();
        let stop = Stop::new();
        let tracks = TestTracks::send(session.as_mut(), 1);
        let name = tracks.names[0].clone();
        let tone = session
            .list(tracks.folder, &stop)
            .unwrap()
            .into_iter()
            .find(|o| o.name == name)
            .expect("the test tone is listed");
        let with_tone = session.space(&stop).unwrap().free;

        session.delete(tone.handle, &stop).unwrap();

        let inside = session.list(tracks.folder, &stop).unwrap();
        assert!(
            inside.iter().all(|o| o.name != name),
            "still listed: {inside:?}"
        );
        let freed = session.space(&stop).unwrap().free - with_tone;
        let step = garmin_music_manager::copy::WATCH_STEP;
        let size = tone.size;
        assert_eq!(
            freed,
            size.div_ceil(step) * step,
            "{size} bytes freed {freed}"
        );

        session.delete(tracks.folder, &stop).unwrap();

        let music = session.list(tracks.music, &stop).unwrap();
        assert!(
            music.iter().all(|o| o.name != tracks.folder_name),
            "the folder is still listed"
        );
    }
}

/// Runs each test in `$suite` against a fresh watch from `$get`, which
/// gives `None` when that watch is not there to test.
macro_rules! suite {
    ($module:ident, $suite:ident, $get:path, [$($test:ident),* $(,)?]) => {
        mod $module {
            $(
                #[test]
                fn $test() {
                    if let Some(w) = $get(stringify!($test)) {
                        super::$suite::$test(&w);
                    }
                }
            )*
        }
    };
}

/// The contract suite, against every watch.
macro_rules! contract_suites {
    ([$($test:ident),* $(,)?]) => {
        suite!(simulated, contract, crate::common::watch::simulated_for, [$($test),*]);
        suite!(mtp_virtual, contract, crate::common::watch::virtual_mtp_for, [$($test),*]);
        suite!(real_watch, contract, crate::common::watch::real_watch, [$($test),*]);
    };
}

/// The MTP code's own suite, against the virtual device and the real watch.
macro_rules! mtp_suites {
    ([$($test:ident),* $(,)?]) => {
        suite!(mtp_virtual_more, mtp_contract, crate::common::watch::virtual_mtp_for, [$($test),*]);
        suite!(real_watch_more, mtp_contract, crate::common::watch::real_watch, [$($test),*]);
    };
}

contract_suites!([
    the_top_holds_the_music_podcasts_and_audiobooks_folders,
    a_sent_file_is_listed_in_its_folder_with_its_size,
    a_send_onto_an_existing_name_is_refused_and_the_file_stays,
    a_sent_file_reads_back_byte_for_byte,
    a_deleted_file_is_gone,
    a_folder_made_by_name_holds_files_and_is_deleted_only_when_empty,
    a_name_that_is_a_path_or_empty_is_refused,
    a_send_bigger_than_the_free_space_is_refused_and_leaves_nothing,
    a_name_in_another_case_is_the_same_name,
    a_list_naming_three_tracks_is_a_playlist_of_them_in_its_order_and_each_track_once,
    a_list_deleted_and_sent_again_under_its_name_has_the_new_order,
]);

mtp_suites!([
    while_a_session_lives_the_watch_cannot_be_opened_again_and_a_drop_lets_go,
    the_name_is_the_model_and_never_the_serial_number,
    the_space_has_a_capacity_and_free_bytes_within_it,
    the_garmin_folder_is_never_listed_or_deleted,
    a_send_stopped_part_way_leaves_nothing_and_the_session_goes_on,
    a_stopped_operation_does_not_start,
]);
