//! Tests at the Copy seam: picks, a watch and the library in, plan and result
//! out. Each test builds the filter library (see `common::filter_library`) in
//! a temp folder and copies onto a simulated watch.

mod common;

use std::sync::Arc;

use common::watch::{WatchUnderTest, simulated_with_capacity};
use garmin_music_manager::config::{ConvertConfig, LibraryConfig};
use garmin_music_manager::convert::Converter;
use garmin_music_manager::copy::{self, Plan, Progress, Report, Tools};
use garmin_music_manager::library::{self, Library};
use garmin_music_manager::store::Store;
use garmin_music_manager::watch::Stop;

/// The filter library in a temp folder, its scan, the state store next to
/// it, a simulated watch, and the tools: ffmpeg as found on this computer
/// and a temp folder of the test's own.
struct Setup {
    dir: tempfile::TempDir,
    library: Library,
    store: Arc<Store>,
    watch: WatchUnderTest,
    temp: tempfile::TempDir,
    tools: Tools,
}

fn setup_with_capacity(capacity: u64) -> Setup {
    setup_with(capacity, |_| {})
}

/// The filter library plus what `more` puts in `share`, then scanned.
fn setup_with(capacity: u64, more: impl FnOnce(&std::path::Path)) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    common::filter_library(dir.path());
    let share = dir.path().join("share");
    more(&share);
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
        library,
        store,
        watch: simulated_with_capacity(capacity),
        temp,
        tools,
    }
}

fn setup() -> Setup {
    setup_with_capacity(10_000_000)
}

impl Setup {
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

    /// Runs a copy of `ids` to the end and gives the result.
    fn copy(&self, ids: &[&str]) -> Report {
        self.copy_with(ids, &Progress::new())
    }

    /// Runs a copy of `ids` to the end, keeping `progress` up to date.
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

    /// The files left in the copy's temp folder.
    fn temp_files(&self) -> Vec<String> {
        std::fs::read_dir(self.temp.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }

    /// The size of the file at `rel` on the watch.
    fn watch_size(&self, rel: &str) -> u64 {
        std::fs::metadata(self.watch_file(rel)).unwrap().len()
    }

    /// The file at `rel` on the watch.
    fn watch_file(&self, rel: &str) -> std::path::PathBuf {
        self.watch.sim().folder().join(rel)
    }

    /// The paths of the files below the watch's kind folders, sorted.
    fn on_watch(&self) -> Vec<String> {
        let mut found = Vec::new();
        let top = self.watch.sim().folder().to_path_buf();
        let mut folders = vec![
            top.join("Music"),
            top.join("Podcasts"),
            top.join("Audiobooks"),
        ];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(&folder).unwrap().flatten() {
                if entry.file_type().unwrap().is_dir() {
                    folders.push(entry.path());
                } else {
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

#[test]
fn the_plan_counts_the_files_the_bytes_to_copy_and_the_free_space_left_afterwards() {
    let s = setup();
    let free = s.free();

    let plan = s.plan(&["music:Band/First Light", "podcast:Show/ep.mp3"]);

    // The album's two tracks (1472 bytes each) and the episode (1459
    // bytes) take 32 KiB each on the watch.
    assert_eq!(plan.files, 3);
    assert_eq!(plan.bytes, 98_304);
    assert_eq!(plan.free, free);
    assert_eq!(plan.free_after, free - 98_304);
    assert!(plan.fits);
    assert_eq!(plan.short_by, 0);
    assert_eq!(plan.already_on_watch, 0);
    assert_eq!(plan.needs_converting, 0);
    assert_eq!(plan.warning, None);
    let items: Vec<(&str, &str, usize)> = plan
        .items
        .iter()
        .map(|i| (i.id.as_str(), i.name.as_str(), i.files.len()))
        .collect();
    assert_eq!(
        items,
        [
            ("music:Band/First Light", "First Light", 2),
            ("podcast:Show/ep.mp3", "Episode One", 1)
        ]
    );
    let _ = &s.dir;
}

#[test]
fn picks_that_do_not_fit_say_by_how_much_and_a_copy_of_them_copies_nothing() {
    let s = setup_with_capacity(3000);
    let free = s.free();

    let plan = s.plan(&["music:Band/First Light"]);
    let report = s.copy(&["music:Band/First Light"]);

    assert!(!plan.fits);
    // Two tracks of 1472 bytes, 32 KiB each on the watch.
    assert_eq!(plan.bytes, 65_536);
    assert_eq!(plan.short_by, 65_536 - free);
    assert!(
        plan.message.starts_with("Does not fit: "),
        "{}",
        plan.message
    );
    assert_eq!(report.state, copy::RunState::Refused);
    assert!(report.line.starts_with("Does not fit: "), "{}", report.line);
    assert_eq!(s.on_watch(), Vec::<String>::new());
    assert!(s.store.kept().copied().is_empty());
}

/// Found by the probe: the watch's free space goes down in steps of 32 KiB
/// per file (a file of 81,379 bytes took 98,304). A pick that fits by its
/// plain sizes but not by the space the watch gives it does not fit.
#[test]
fn the_fit_check_counts_each_file_rounded_up_to_32_kib_as_the_watch_takes_it() {
    let s = setup_with_capacity(70_000);
    let free = s.free();

    let plan = s.plan(&["music:Band/First Light", "podcast:Show/ep.mp3"]);

    // Three files of 1472, 1472 and 1459 bytes take 32,768 bytes each.
    assert!(free > 4403 && free < 98_304, "free {free}");
    assert_eq!(plan.bytes, 98_304);
    assert!(!plan.fits);
    assert_eq!(plan.short_by, 98_304 - free);
    assert_eq!(plan.free_after, 0);
    let sizes: Vec<u64> = plan
        .items
        .iter()
        .flat_map(|i| &i.files)
        .map(|f| f.size)
        .collect();
    assert_eq!(sizes, [1472, 1472, 1459]);

    let one = s.plan(&["music:rain.mp3"]);

    assert!(one.fits);
    assert_eq!(one.bytes, 32_768);
    assert_eq!(one.free_after, free - 32_768);
}

#[test]
fn each_file_lands_in_the_watch_folder_for_its_kind_and_goes_into_the_copy_record() {
    let s = setup();

    let report = s.copy(&[
        "music:Band/First Light",
        "music:rain.mp3",
        "podcast:Show/ep.mp3",
        "audiobook:Book",
        "audiobook:Single.m4b",
    ]);

    assert_eq!(
        s.on_watch(),
        [
            "Audiobooks/Fixture Book/01.m4b",
            "Audiobooks/Single/Single.m4b",
            "Music/Fixture Band/First Light/1.mp3",
            "Music/Fixture Band/First Light/2.mp3",
            "Music/Other Band/Second Wind/rain.mp3",
            "Podcasts/Fixture Show/ep.mp3",
        ]
    );
    assert_eq!(report.state, copy::RunState::Done);
    assert_eq!((report.copied, report.of), (5, 5));
    assert_eq!(report.line, "5 of 5 copied.");
    assert_eq!(
        report.unplug.as_deref(),
        Some("Unplug the watch so it can index the new files.")
    );
    assert!(report.items.iter().all(|i| i.step == copy::Step::Done));
    // The music goes as it is: 1472 + 1472 + 1467. The episode and the
    // books carry the kind tag, so they are sent as the sizes that arrived.
    let book = s.watch_size("Audiobooks/Fixture Book/01.m4b");
    let single = s.watch_size("Audiobooks/Single/Single.m4b");
    let episode = s.watch_size("Podcasts/Fixture Show/ep.mp3");
    let sent = 1472 + 1472 + 1467 + episode + book + single;
    assert_eq!(
        report.totals,
        copy::Totals {
            files: 6,
            files_done: 6,
            bytes: sent,
            bytes_done: sent
        }
    );
    let mut record: Vec<(String, String, u64)> = s
        .store
        .kept()
        .copied()
        .iter()
        .map(|c| (c.library_id.clone(), c.watch_path.clone(), c.size))
        .collect();
    record.sort();
    assert_eq!(
        record,
        [
            (
                "audiobook:Book/01.m4b".into(),
                "Audiobooks/Fixture Book/01.m4b".into(),
                book
            ),
            (
                "audiobook:Single.m4b".into(),
                "Audiobooks/Single/Single.m4b".into(),
                single
            ),
            (
                "music:Band/First Light/1.mp3".into(),
                "Music/Fixture Band/First Light/1.mp3".into(),
                1472
            ),
            (
                "music:Band/First Light/2.mp3".into(),
                "Music/Fixture Band/First Light/2.mp3".into(),
                1472
            ),
            (
                "music:rain.mp3".into(),
                "Music/Other Band/Second Wind/rain.mp3".into(),
                1467
            ),
            (
                "podcast:Show/ep.mp3".into(),
                "Podcasts/Fixture Show/ep.mp3".into(),
                episode
            ),
        ]
    );
}

#[test]
fn copying_the_same_pick_twice_copies_nothing_the_second_time_and_says_already_on_the_watch() {
    let s = setup();
    s.copy(&["music:Band/First Light", "podcast:Show/ep.mp3"]);

    let plan = s.plan(&["music:Band/First Light", "podcast:Show/ep.mp3"]);
    let again = s.copy(&["music:Band/First Light", "podcast:Show/ep.mp3"]);

    assert_eq!((plan.files, plan.bytes, plan.already_on_watch), (0, 0, 3));
    assert_eq!(again.state, copy::RunState::Done);
    let steps: Vec<copy::Step> = again.items.iter().map(|i| i.step).collect();
    assert_eq!(
        steps,
        [copy::Step::AlreadyOnWatch, copy::Step::AlreadyOnWatch]
    );
    assert_eq!(
        again.line,
        "Nothing copied: everything picked is already on the watch."
    );
    assert_eq!(again.unplug, None);
    assert_eq!(
        s.on_watch(),
        [
            "Music/Fixture Band/First Light/1.mp3",
            "Music/Fixture Band/First Light/2.mp3",
            "Podcasts/Fixture Show/ep.mp3",
        ]
    );
}

/// The tools with the dotfile's `[convert] ffmpeg` naming a program that
/// does not exist: no converting.
fn without_ffmpeg(s: &mut Setup) {
    let config = ConvertConfig {
        ffmpeg: Some(s.dir.path().join("no-such-ffmpeg")),
    };
    s.tools.converter = Converter::find(&config);
}

#[test]
fn without_ffmpeg_files_that_need_converting_are_marked_and_not_copied_while_the_rest_copies() {
    let mut s = setup_with(10_000_000, |share| {
        common::put(share, "Music/Band/First Light/3.flac", "tagged.flac");
    });
    without_ffmpeg(&mut s);

    let plan = s.plan(&["music:Band/First Light"]);
    let report = s.copy(&["music:Band/First Light"]);

    assert_eq!(
        (plan.files, plan.bytes, plan.needs_converting),
        (2, 65_536, 1)
    );
    let planned_flac = plan.items[0]
        .files
        .iter()
        .find(|f| f.id.ends_with("3.flac"))
        .unwrap();
    assert_eq!(planned_flac.action, copy::Action::NeedsConverting);
    assert!(
        plan.convert_note
            .as_deref()
            .is_some_and(|n| n.contains("ffmpeg")),
        "{:?}",
        plan.convert_note
    );
    let album = &report.items[0];
    assert_eq!(album.step, copy::Step::Done);
    assert_eq!(album.why, None);
    let flac = album
        .files
        .iter()
        .find(|f| f.id.ends_with("3.flac"))
        .unwrap();
    assert_eq!(flac.step, copy::Step::NeedsConverting);
    assert_eq!(
        flac.why.as_deref(),
        Some("needs converting, and ffmpeg was not found")
    );
    assert_eq!(
        report.line,
        "1 of 1 copied. 1 file needs converting and was not copied: ffmpeg was not found."
    );
    assert_eq!(
        s.on_watch(),
        [
            "Music/Fixture Band/First Light/1.mp3",
            "Music/Fixture Band/First Light/2.mp3",
        ]
    );
    let again = s.copy(&["music:Band/First Light"]);
    assert_eq!(again.items[0].step, copy::Step::NeedsConverting);
    assert_eq!(
        again.line,
        "Nothing copied. 1 file needs converting and was not copied: ffmpeg was not found."
    );
}

#[test]
fn names_are_made_safe_for_the_watch() {
    let long = "a".repeat(130);
    let s = setup_with(10_000_000, |share| {
        common::put(
            share,
            "Music/Caf\u{e9} *Live*/01 \u{201c}Intro\u{201d} | Part?.mp3",
            "untagged.mp3",
        );
        common::put(
            share,
            "Podcasts/ .Hidden Show. /  ep   one .mp3",
            "untagged.mp3",
        );
        common::put(share, &format!("Books/{long}.m4b"), "untagged.m4b");
    });

    let report = s.copy(&[
        "music:Caf\u{e9} *Live*",
        "podcast: .Hidden Show. ",
        &format!("audiobook:{long}.m4b"),
    ]);

    assert_eq!(report.line, "3 of 3 copied.");
    let a96 = "a".repeat(96);
    let a100 = "a".repeat(100);
    let expected = [
        format!("Audiobooks/{a100}/{a96}.m4b"),
        "Music/Caf_ _Live_/01 _Intro_ _ Part_.mp3".to_string(),
        "Podcasts/Hidden Show/ep one.mp3".to_string(),
    ];
    assert_eq!(s.on_watch(), expected);
}

#[test]
fn nothing_on_the_watch_is_overwritten_a_taken_name_gets_the_next_free_one() {
    let s = setup();
    s.watch.put_foreign(
        "Music/Fixture Band/First Light/1.mp3",
        b"another tool's file",
    );
    s.watch
        .put_foreign("Music/Fixture Band/First Light/2.MP3", b"and another");
    s.watch
        .put_foreign("Music/Fixture Band/First Light/2-2.mp3", b"and one more");

    let report = s.copy(&["music:Band/First Light"]);

    assert_eq!(report.line, "1 of 1 copied.");
    assert_eq!(
        s.on_watch(),
        [
            "Music/Fixture Band/First Light/1-2.mp3",
            "Music/Fixture Band/First Light/1.mp3",
            "Music/Fixture Band/First Light/2-2.mp3",
            "Music/Fixture Band/First Light/2-3.mp3",
            "Music/Fixture Band/First Light/2.MP3",
        ]
    );
    let folder = s
        .watch
        .sim()
        .folder()
        .join("Music/Fixture Band/First Light");
    assert_eq!(
        std::fs::read(folder.join("1.mp3")).unwrap(),
        b"another tool's file"
    );
    assert_eq!(std::fs::read(folder.join("2.MP3")).unwrap(), b"and another");
    assert_eq!(
        std::fs::read(folder.join("2-2.mp3")).unwrap(),
        b"and one more"
    );
}

#[test]
fn a_silently_dropped_file_is_reported_failed_and_its_name_is_not_used_again() {
    let s = setup();
    s.watch.sim().drop_next_send();

    let first = s.copy(&["music:Band/First Light"]);
    let again = s.copy(&["music:Band/First Light"]);

    assert_eq!(first.state, copy::RunState::Done);
    assert_eq!(first.line, "0 of 1 copied.");
    let album = &first.items[0];
    assert_eq!(album.step, copy::Step::Failed);
    assert_eq!(
        album.why.as_deref(),
        Some("the file did not arrive on the watch")
    );
    let steps: Vec<copy::Step> = album.files.iter().map(|f| f.step).collect();
    assert_eq!(steps, [copy::Step::Failed, copy::Step::Done]);
    assert_eq!(again.line, "1 of 1 copied.");
    assert_eq!(
        s.on_watch(),
        [
            "Music/Fixture Band/First Light/1-2.mp3",
            "Music/Fixture Band/First Light/2.mp3",
        ]
    );
}

#[test]
fn a_file_of_the_wrong_size_on_the_watch_is_deleted_reported_failed_and_its_name_not_used_again() {
    let s = setup();
    s.watch.sim().cut_next_send(1000);

    let first = s.copy(&["music:rain.mp3"]);

    assert_eq!(first.line, "0 of 1 copied.");
    assert_eq!(
        first.items[0].why.as_deref(),
        Some("the file on the watch has the wrong size (1000 of 1467 bytes)")
    );
    assert_eq!(s.on_watch(), Vec::<String>::new());
    assert!(s.store.kept().copied().is_empty());

    let again = s.copy(&["music:rain.mp3"]);

    assert_eq!(again.line, "1 of 1 copied.");
    assert_eq!(s.on_watch(), ["Music/Other Band/Second Wind/rain-2.mp3"]);
}

#[test]
fn unplugged_part_way_the_finished_files_stay_and_retry_copies_only_the_failed_ones() {
    let s = setup();
    let picks = [
        "music:rain.mp3",
        "podcast:Show/ep.mp3",
        "audiobook:Book",
        "audiobook:Single.m4b",
    ];
    // rain.mp3 and ep.mp3 (2538 bytes with the kind tag) arrive, the book's
    // file is cut off after 1000 bytes.
    s.watch.sim().unplug_after_bytes(1467 + 2538 + 1000);

    let broken = s.copy(&picks);

    assert_eq!(broken.state, copy::RunState::Stopped);
    assert_eq!(broken.line, "2 of 4 copied.");
    assert_eq!(broken.reason.as_deref(), Some("The watch was unplugged."));
    let steps: Vec<(&str, copy::Step, Option<&str>)> = broken
        .items
        .iter()
        .map(|i| (i.id.as_str(), i.step, i.why.as_deref()))
        .collect();
    let unplugged = Some("the watch was unplugged");
    assert_eq!(
        steps,
        [
            ("music:rain.mp3", copy::Step::Done, None),
            ("podcast:Show/ep.mp3", copy::Step::Done, None),
            ("audiobook:Book", copy::Step::Failed, unplugged),
            ("audiobook:Single.m4b", copy::Step::Failed, unplugged),
        ]
    );
    assert_eq!(
        broken.failed_ids(),
        ["audiobook:Book", "audiobook:Single.m4b"]
    );
    assert_eq!(s.store.kept().copied().len(), 2);

    s.watch.sim().plug_in();
    let retried = s.copy(&["audiobook:Book", "audiobook:Single.m4b"]);

    assert_eq!(retried.line, "2 of 2 copied.");
    // The part of 01.m4b the unplug left is gone, and its name is not used.
    assert_eq!(
        s.on_watch(),
        [
            "Audiobooks/Fixture Book/01-2.m4b",
            "Audiobooks/Single/Single.m4b",
            "Music/Other Band/Second Wind/rain.mp3",
            "Podcasts/Fixture Show/ep.mp3",
        ]
    );
    assert_eq!(s.store.kept().copied().len(), 4);
}

/// Leaves rain.mp3 (1467 bytes) half sent: the cable is pulled after 1000
/// bytes, so the send under way stays noted. Gives its path in the
/// simulated watch's folder.
fn half_sent_rain(s: &Setup) -> std::path::PathBuf {
    s.watch.sim().unplug_after_bytes(1000);
    let broken = s.copy(&["music:rain.mp3"]);
    assert_eq!(broken.state, copy::RunState::Stopped);
    s.watch.sim().plug_in();
    let path = s
        .watch
        .sim()
        .folder()
        .join("Music/Other Band/Second Wind/rain.mp3");
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 1000);
    path
}

#[test]
fn a_file_noted_as_being_sent_that_is_whole_on_the_watch_is_kept_and_recorded_as_copied() {
    let s = setup();
    let path = half_sent_rain(&s);
    // The watch got the whole file after all; the program never recorded it.
    std::fs::copy(common::fixture("rain.mp3"), &path).unwrap();

    let again = s.copy(&["music:rain.mp3"]);

    assert_eq!(
        again.line,
        "Nothing copied: everything picked is already on the watch."
    );
    assert_eq!(s.on_watch(), ["Music/Other Band/Second Wind/rain.mp3"]);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        std::fs::read(common::fixture("rain.mp3")).unwrap()
    );
    let kept = s.store.kept();
    let record: Vec<(&str, &str, u64)> = kept
        .copied()
        .iter()
        .map(|c| (c.library_id.as_str(), c.watch_path.as_str(), c.size))
        .collect();
    assert_eq!(
        record,
        [(
            "music:rain.mp3",
            "Music/Other Band/Second Wind/rain.mp3",
            1467
        )]
    );
}

#[test]
fn a_larger_file_at_the_path_noted_as_being_sent_is_left_alone() {
    let s = setup();
    let path = half_sent_rain(&s);
    // Another tool put its own file at that path in the meantime.
    std::fs::write(&path, vec![7u8; 2000]).unwrap();

    let again = s.copy(&["music:rain.mp3"]);

    assert_eq!(again.line, "1 of 1 copied.");
    assert_eq!(std::fs::read(&path).unwrap(), vec![7u8; 2000]);
    assert_eq!(
        s.on_watch(),
        [
            "Music/Other Band/Second Wind/rain-2.mp3",
            "Music/Other Band/Second Wind/rain.mp3",
        ]
    );
    let kept = s.store.kept();
    let paths: Vec<&str> = kept
        .copied()
        .iter()
        .map(|c| c.watch_path.as_str())
        .collect();
    assert_eq!(paths, ["Music/Other Band/Second Wind/rain-2.mp3"]);
}

#[test]
fn a_folder_at_the_path_noted_as_being_sent_is_left_alone() {
    let s = setup();
    let path = half_sent_rain(&s);
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    std::fs::write(path.join("inside.txt"), b"kept").unwrap();

    let again = s.copy(&["music:rain.mp3"]);

    assert_eq!(again.line, "1 of 1 copied.");
    assert_eq!(std::fs::read(path.join("inside.txt")).unwrap(), b"kept");
    assert_eq!(s.store.sending_now(), None);
}

#[test]
fn an_older_state_file_noting_only_the_path_being_sent_leaves_the_file_there_alone() {
    let s = setup();
    s.watch
        .put_foreign_fixture("Music/Other Band/Second Wind/rain.mp3", "rain.mp3");
    let state = s
        .dir
        .path()
        .join("share/Music/.garmin-music-manager/state.json");
    std::fs::create_dir_all(state.parent().unwrap()).unwrap();
    std::fs::write(
        &state,
        r#"{ "version": 1, "sending": "Music/Other Band/Second Wind/rain.mp3" }"#,
    )
    .unwrap();

    let again = s.copy(&["podcast:Show/ep.mp3"]);

    assert_eq!(again.line, "1 of 1 copied.");
    assert_eq!(
        s.on_watch(),
        [
            "Music/Other Band/Second Wind/rain.mp3",
            "Podcasts/Fixture Show/ep.mp3",
        ]
    );
    assert_eq!(s.store.sending_now(), None);
}

#[test]
fn a_flac_file_arrives_converted_to_mp3_with_its_tags_and_the_original_untouched() {
    let s = setup_with(10_000_000, |share| {
        common::put(share, "Music/Flac Album/1.flac", "tagged.flac");
    });
    let original = s.dir.path().join("share/Music/Flac Album/1.flac");

    let report = s.copy(&["music:Flac Album"]);

    assert_eq!(report.line, "1 of 1 copied.");
    assert_eq!(s.on_watch(), ["Music/Fixture Band/First Light/1.mp3"]);
    let arrived = s.watch_file("Music/Fixture Band/First Light/1.mp3");
    assert_eq!(common::audio_format(&arrived), "mpeg");
    assert_eq!(
        common::tags(&arrived),
        (
            "Flac Song".into(),
            "Fixture Band".into(),
            "First Light".into()
        )
    );
    assert_eq!(
        std::fs::read(&original).unwrap(),
        std::fs::read(common::fixture("tagged.flac")).unwrap()
    );
    assert_eq!(s.temp_files(), Vec::<String>::new());
}

#[test]
fn ogg_opus_wma_and_alac_files_arrive_converted_to_mp3_with_their_tags() {
    let s = setup_with(10_000_000, |share| {
        common::put(share, "Music/Mixed/1.ogg", "tagged.ogg");
        common::put(share, "Music/Mixed/2.opus", "tagged.opus");
        common::put(share, "Music/Mixed/3.wma", "tagged.wma");
        common::put(share, "Music/Mixed/4.m4a", "tagged-alac.m4a");
    });

    let report = s.copy(&["music:Mixed"]);

    assert_eq!(report.line, "1 of 1 copied.");
    let expected = [
        ("1.mp3", "Ogg Song", "1.ogg", "tagged.ogg"),
        ("2.mp3", "Opus Song", "2.opus", "tagged.opus"),
        ("3.mp3", "Wma Song", "3.wma", "tagged.wma"),
        ("4.mp3", "Alac Song", "4.m4a", "tagged-alac.m4a"),
    ];
    for (arrived, title, original, fixture) in expected {
        let arrived = s.watch_file(&format!("Music/Fixture Band/Converted/{arrived}"));
        assert_eq!(
            common::audio_format(&arrived),
            "mpeg",
            "{}",
            arrived.display()
        );
        assert_eq!(
            common::tags(&arrived),
            (title.into(), "Fixture Band".into(), "Converted".into())
        );
        let original = s.dir.path().join("share/Music/Mixed").join(original);
        assert_eq!(
            std::fs::read(&original).unwrap(),
            std::fs::read(common::fixture(fixture)).unwrap()
        );
    }
    assert_eq!(s.temp_files(), Vec::<String>::new());
}

#[test]
fn a_converted_file_keeps_its_cover_art() {
    let s = setup_with(10_000_000, |share| {
        common::put(share, "Music/Covered/1.flac", "covered.flac");
    });

    let report = s.copy(&["music:Covered"]);

    assert_eq!(report.line, "1 of 1 copied.");
    let arrived = s.watch_file("Music/Fixture Band/Converted/1.mp3");
    assert_eq!(
        common::tags(&arrived),
        (
            "Covered Song".into(),
            "Fixture Band".into(),
            "Converted".into()
        )
    );
    assert_eq!(
        common::pictures(&arrived),
        [std::fs::read(common::fixture("cover.png")).unwrap()]
    );
}

#[test]
fn the_plan_counts_a_file_to_convert_with_an_estimated_size_and_says_it_is_an_estimate() {
    let s = setup_with(10_000_000, |share| {
        common::put(share, "Music/Band/First Light/3.flac", "tagged.flac");
        common::put(share, "Music/Mixed/1.opus", "tagged.opus");
    });
    let free = s.free();

    let plan = s.plan(&["music:Band/First Light", "music:Mixed"]);

    // FLAC: 30 % of 12068 bytes, rounded up, is 3621. Opus: 250 % of 1042
    // bytes is 2605. Plus 1472 + 1472 for the two MP3 tracks. On the watch
    // each of the four takes 32 KiB.
    assert_eq!(plan.files, 4);
    assert_eq!(plan.converting, 2);
    assert_eq!(plan.needs_converting, 0);
    assert_eq!(plan.bytes, 4 * 32_768);
    assert_eq!(plan.free_after, free - 4 * 32_768);
    assert!(plan.estimated);
    let flac = plan.items[0]
        .files
        .iter()
        .find(|f| f.id.ends_with("3.flac"))
        .unwrap();
    assert_eq!(
        (flac.action, flac.size, flac.estimated),
        (copy::Action::Convert, 3621, true)
    );
    assert!(!plan.items[0].files[0].estimated);
    assert!(
        plan.message.starts_with("About ")
            && plan
                .message
                .ends_with("free after the copy. Converted sizes are estimates."),
        "{}",
        plan.message
    );
}

#[test]
fn a_converted_file_goes_into_the_copy_record_so_a_second_copy_of_it_copies_nothing() {
    let s = setup_with(10_000_000, |share| {
        common::put(share, "Music/Flac Album/1.flac", "tagged.flac");
    });

    let first = s.copy(&["music:Flac Album"]);
    let arrived = s.watch_file("Music/Fixture Band/First Light/1.mp3");
    let real_size = std::fs::metadata(&arrived).unwrap().len();
    let plan = s.plan(&["music:Flac Album"]);
    let again = s.copy(&["music:Flac Album"]);

    // The report gives the real size once it is known, not the estimate.
    assert_eq!(first.items[0].files[0].size, real_size);
    assert_eq!(first.totals.bytes, real_size);
    assert_eq!(first.totals.bytes_done, real_size);
    let kept = s.store.kept();
    let record: Vec<(&str, &str, u64)> = kept
        .copied()
        .iter()
        .map(|c| (c.library_id.as_str(), c.watch_path.as_str(), c.size))
        .collect();
    assert_eq!(
        record,
        [(
            "music:Flac Album/1.flac",
            "Music/Fixture Band/First Light/1.mp3",
            real_size
        )]
    );
    assert_eq!((plan.files, plan.already_on_watch), (0, 1));
    assert_eq!(
        again.line,
        "Nothing copied: everything picked is already on the watch."
    );
    assert_eq!(s.on_watch(), ["Music/Fixture Band/First Light/1.mp3"]);
}

#[test]
fn no_temp_file_is_left_after_a_failed_send_of_a_converted_file_or_when_the_run_breaks() {
    let s = setup_with(10_000_000, |share| {
        common::put(share, "Music/Flac Album/1.flac", "tagged.flac");
        common::put(share, "Music/Ogg Album/1.ogg", "tagged.ogg");
    });
    s.watch.sim().drop_next_send();

    let dropped = s.copy(&["music:Flac Album"]);

    assert_eq!(
        dropped.items[0].why.as_deref(),
        Some("the file did not arrive on the watch")
    );
    assert_eq!(s.temp_files(), Vec::<String>::new());

    s.watch.sim().unplug_after_bytes(100);
    let broken = s.copy(&["music:Ogg Album", "music:Flac Album"]);

    assert_eq!(broken.state, copy::RunState::Stopped);
    assert_eq!(broken.line, "0 of 2 copied.");
    assert_eq!(s.temp_files(), Vec::<String>::new());
}

/// Found with a real library: a file named like audio that holds only video.
/// It fails alone, with a reason a person can read.
#[test]
fn a_file_with_no_audio_in_it_fails_saying_so_and_the_rest_still_copies() {
    let s = setup_with(10_000_000, |share| {
        common::put(share, "Music/Mixed/1.ogg", "video-only.ogg");
        common::put(share, "Music/Mixed/2.flac", "tagged.flac");
    });

    let report = s.copy(&["music:Mixed"]);

    let files: Vec<(copy::Step, Option<&str>)> = report
        .items
        .iter()
        .flat_map(|item| &item.files)
        .map(|f| (f.step, f.why.as_deref()))
        .collect();
    assert!(
        files.contains(&(
            copy::Step::Failed,
            Some("could not convert it: the file has no audio in it")
        )),
        "{files:?}"
    );
    assert!(files.contains(&(copy::Step::Done, None)), "{files:?}");
    assert_eq!(files.len(), 2, "{files:?}");
    assert_eq!(s.temp_files(), Vec::<String>::new());
}

#[test]
fn a_file_ffmpeg_cannot_convert_fails_with_the_reason_and_the_rest_still_copies() {
    let s = setup_with(10_000_000, |share| {
        common::put_text(share, "Music/Broken/1.flac", "not audio at all");
        common::put(share, "Music/Broken/2.flac", "tagged.flac");
    });

    let report = s.copy(&["music:Broken"]);

    let files: Vec<(copy::Step, bool)> = report.items[0]
        .files
        .iter()
        .map(|f| {
            let why = f.why.as_deref().unwrap_or_default();
            (
                f.step,
                why.starts_with("could not convert it: ffmpeg failed: "),
            )
        })
        .collect();
    assert_eq!(
        files,
        [(copy::Step::Failed, true), (copy::Step::Done, false)],
        "{report:?}"
    );
    assert_eq!(report.line, "0 of 1 copied.");
    assert_eq!(s.on_watch(), ["Music/Fixture Band/First Light/2.mp3"]);
    assert_eq!(s.temp_files(), Vec::<String>::new());
}

/// Found on the real watch: a file sent under an audio name whose bytes are
/// not audio is kept there as an object nobody can list or delete. Such a
/// file in the library fails alone and never reaches the watch, not on Retry
/// either; the rest of the pick still copies. With ffmpeg there, it is tried
/// as a damaged file first: what ffmpeg cannot make into audio is not sent.
#[test]
fn a_file_named_like_audio_that_does_not_read_as_audio_is_never_sent_and_the_rest_still_copies() {
    let s = setup_with(10_000_000, put_not_audio);

    never_sent(
        &s,
        "the file is damaged and could not be repaired; it was not sent",
    );
}

#[test]
fn without_ffmpeg_a_file_that_does_not_read_as_audio_is_never_sent_and_says_it_is_not_audio() {
    let mut s = setup_with(10_000_000, put_not_audio);
    without_ffmpeg(&mut s);

    never_sent(&s, "the file does not read as audio; it was not sent");
}

/// Files named like audio that are not audio (empty, text, a web page,
/// noise), and one good file, in album "Broken" and show "Noise".
fn put_not_audio(share: &std::path::Path) {
    common::put_bytes(share, "Music/Broken/1 empty.mp3", b"");
    common::put_text(
        share,
        "Music/Broken/2 text.mp3",
        "not audio, only some text\n",
    );
    common::put_bytes(
        share,
        "Music/Broken/3 noise.mp3",
        &common::noise(64 * 1024, 1),
    );
    common::put_bytes(
        share,
        "Music/Broken/4 noise.m4a",
        &common::noise(64 * 1024, 2),
    );
    common::put(share, "Music/Broken/5 good.mp3", "untagged.mp3");
    common::put_text(
        share,
        "Music/Broken/6 page.mp3",
        "<!DOCTYPE html>\n<html><head><title>Song</title></head>\
         <body><p>Download the song here.</p></body></html>\n",
    );
    common::put_bytes(
        share,
        "Podcasts/Noise/noise.mp3",
        &common::noise(64 * 1024, 3),
    );
}

/// Copies what [`put_not_audio`] put, then retries the failed picks, and
/// checks that only the good file was sent and the others failed with `why`.
fn never_sent(s: &Setup, why: &str) {
    let picks = ["music:Broken", "podcast:Noise"];

    let report = s.copy(&picks);
    let again = s.copy(
        &report
            .failed_ids()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );

    let failed = Some(why);
    let files: Vec<(&str, copy::Step, Option<&str>)> = report
        .items
        .iter()
        .flat_map(|item| &item.files)
        .map(|f| (f.title.as_str(), f.step, f.why.as_deref()))
        .collect();
    assert_eq!(
        files,
        [
            ("1 empty", copy::Step::Failed, failed),
            ("2 text", copy::Step::Failed, failed),
            ("3 noise", copy::Step::Failed, failed),
            ("4 noise", copy::Step::Failed, failed),
            ("5 good", copy::Step::Done, None),
            ("6 page", copy::Step::Failed, failed),
            ("noise", copy::Step::Failed, failed),
        ]
    );
    assert_eq!(report.state, copy::RunState::Done);
    assert_eq!(again.line, "0 of 2 copied.");
    assert_eq!(s.on_watch(), ["Music/Broken/5 good.mp3"]);
    assert_eq!(s.temp_files(), Vec::<String>::new());
}

/// Found with a real library: a real song whose tag is damaged, which ffmpeg
/// plays but the tag library cannot read. It is repaired through ffmpeg on
/// the way (no re-encoding), checked again, and sent; a second copy of the
/// same picks copies nothing.
#[test]
fn a_real_song_with_a_damaged_tag_is_repaired_on_the_way_and_a_second_copy_copies_nothing() {
    let damaged =
        common::mp3_with_damaged_comment("untagged.mp3", "Hurt Song", "Hurt Band", "Damaged");
    let s = setup_with(10_000_000, |share| {
        common::put_bytes(share, "Music/Damaged/1 hurt.mp3", &damaged);
        common::put_bytes(share, "Podcasts/Hurt/ep.mp3", &damaged);
    });
    let library_file = s.dir.path().join("share/Music/Damaged/1 hurt.mp3");
    // The fixture is what the real library had: the tag library refuses it,
    // ffmpeg reads it to the end.
    assert!(lofty::read_from_path(&library_file).is_err());
    let read = std::process::Command::new(s.tools.converter.ffmpeg().unwrap())
        .args(["-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(&library_file)
        .args(["-f", "null", "-"])
        .output()
        .unwrap();
    assert!(read.status.success(), "{read:?}");
    let picks = ["music:Damaged", "podcast:Hurt"];

    let report = s.copy(&picks);
    let plan = s.plan(&picks);
    let again = s.copy(&picks);

    let files: Vec<(copy::Step, Option<&str>)> = report
        .items
        .iter()
        .flat_map(|item| &item.files)
        .map(|f| (f.step, f.why.as_deref()))
        .collect();
    assert_eq!(files, [(copy::Step::Done, None), (copy::Step::Done, None)]);
    assert_eq!(report.line, "2 of 2 copied.");
    assert_eq!(
        s.on_watch(),
        ["Music/Damaged/1 hurt.mp3", "Podcasts/Hurt/ep.mp3"]
    );
    // What arrived reads as audio, with the tags ffmpeg could read, and the
    // episode with its kind as its genre.
    let music = s.watch_file("Music/Damaged/1 hurt.mp3");
    let episode = s.watch_file("Podcasts/Hurt/ep.mp3");
    assert_eq!(
        common::tags(&music),
        (
            "Hurt Song".to_string(),
            "Hurt Band".to_string(),
            "Damaged".to_string()
        )
    );
    assert_eq!(common::genre(&episode).as_deref(), Some("Podcast"));
    // The repaired file is another size than the library file: the report,
    // the check on the watch and the copy record go by what was sent.
    let sent = s.watch_size("Music/Damaged/1 hurt.mp3");
    assert_ne!(sent, damaged.len() as u64);
    assert_eq!(report.items[0].files[0].size, sent);
    let kept = s.store.kept();
    let recorded: Vec<(&str, u64)> = kept
        .copied()
        .iter()
        .map(|c| (c.watch_path.as_str(), c.size))
        .collect();
    assert!(
        recorded.contains(&("Music/Damaged/1 hurt.mp3", sent)),
        "{recorded:?}"
    );
    assert_eq!((plan.files, plan.already_on_watch), (0, 2));
    assert_eq!(
        again.line,
        "Nothing copied: everything picked is already on the watch."
    );
    assert_eq!(
        s.on_watch(),
        ["Music/Damaged/1 hurt.mp3", "Podcasts/Hurt/ep.mp3"]
    );
    assert_eq!(s.temp_files(), Vec::<String>::new());
}

/// A folder on the watch that the watch refuses to list does not stop the
/// copy: the files meant for it fail with the watch's reason, the rest copy.
#[test]
fn a_pick_for_a_folder_the_watch_cannot_list_fails_with_the_watchs_reason_and_the_rest_copies() {
    let s = setup();
    s.watch
        .put_foreign_fixture("Music/Fixture Band/old.mp3", "untagged.mp3");
    s.watch.sim().refuse_to_list("Music/Fixture Band");

    let report = s.copy(&["music:Band/First Light", "podcast:Show/ep.mp3"]);

    let items: Vec<(&str, copy::Step, Option<&str>)> = report
        .items
        .iter()
        .map(|i| (i.id.as_str(), i.step, i.why.as_deref()))
        .collect();
    assert_eq!(
        items,
        [
            (
                "music:Band/First Light",
                copy::Step::Failed,
                Some("the watch refused: general error")
            ),
            ("podcast:Show/ep.mp3", copy::Step::Done, None),
        ]
    );
    assert_eq!(report.state, copy::RunState::Done);
    assert_eq!(report.line, "1 of 2 copied.");
    assert_eq!(
        s.on_watch(),
        ["Music/Fixture Band/old.mp3", "Podcasts/Fixture Show/ep.mp3"]
    );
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
            start.elapsed() < std::time::Duration::from_secs(10),
            "not reached within 10 s: {report:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn cancel_stops_after_the_file_being_copied_and_leaves_the_rest_as_it_was() {
    let s = setup();
    s.watch.sim().hold_sends(true);
    let progress = Progress::new();

    let report = std::thread::scope(|scope| {
        let copying =
            scope.spawn(|| s.copy_with(&["music:rain.mp3", "podcast:Show/ep.mp3"], &progress));
        let mid_file = wait_for(&progress, |r| {
            r.items
                .first()
                .is_some_and(|i| i.step == copy::Step::Copying)
        });
        assert_eq!(mid_file.state, copy::RunState::Running);
        assert_eq!(mid_file.line, "Copying: 0 of 2 copied.");
        progress.cancel();
        s.watch.sim().hold_sends(false);
        copying.join().unwrap()
    });

    assert_eq!(report.state, copy::RunState::Cancelled);
    let steps: Vec<copy::Step> = report.items.iter().map(|i| i.step).collect();
    assert_eq!(steps, [copy::Step::Done, copy::Step::NotCopied]);
    assert_eq!(report.line, "1 of 2 copied.");
    assert!(report.unplug.is_some());
    assert_eq!(s.on_watch(), ["Music/Other Band/Second Wind/rain.mp3"]);
    assert_eq!(report, progress.report());
}

#[test]
fn progress_shows_converting_and_a_cancel_while_converting_stops_after_that_file_leaving_no_temp_file()
 {
    let mut s = setup_with(10_000_000, |share| {
        common::put(share, "Music/Flac Album/1.flac", "tagged.flac");
        common::put(share, "Music/Ogg Album/1.ogg", "tagged.ogg");
    });
    let gate = s.dir.path().join("gate");
    let config = ConvertConfig {
        ffmpeg: Some(common::gated_ffmpeg(s.dir.path(), &gate)),
    };
    s.tools.converter = Converter::find(&config);
    let progress = Progress::new();

    let report = std::thread::scope(|scope| {
        let copying =
            scope.spawn(|| s.copy_with(&["music:Flac Album", "music:Ogg Album"], &progress));
        let converting = wait_for(&progress, |r| {
            r.items
                .first()
                .is_some_and(|i| i.step == copy::Step::Converting)
        });
        assert_eq!(converting.items[0].files[0].step, copy::Step::Converting);
        assert_eq!(converting.line, "Copying: 0 of 2 copied.");
        progress.cancel();
        std::fs::write(&gate, b"").unwrap();
        copying.join().unwrap()
    });

    assert_eq!(report.state, copy::RunState::Cancelled);
    let steps: Vec<copy::Step> = report.items.iter().map(|i| i.step).collect();
    assert_eq!(steps, [copy::Step::Done, copy::Step::NotCopied]);
    assert_eq!(s.on_watch(), ["Music/Fixture Band/First Light/1.mp3"]);
    assert_eq!(s.temp_files(), Vec::<String>::new());
}

#[test]
fn progress_shows_converting_while_a_damaged_file_is_repaired_and_a_cancel_then_leaves_no_temp_file()
 {
    let mut s = setup_with(10_000_000, |share| {
        let damaged =
            common::mp3_with_damaged_comment("untagged.mp3", "Hurt Song", "Hurt Band", "Damaged");
        common::put_bytes(share, "Music/Damaged/1 hurt.mp3", &damaged);
    });
    let gate = s.dir.path().join("gate");
    let config = ConvertConfig {
        ffmpeg: Some(common::gated_ffmpeg(s.dir.path(), &gate)),
    };
    s.tools.converter = Converter::find(&config);
    let progress = Progress::new();

    let report = std::thread::scope(|scope| {
        let copying = scope.spawn(|| s.copy_with(&["music:Damaged", "music:rain.mp3"], &progress));
        // Opens the gate also when an assert below fails, so the copy ends
        // and the test fails instead of waiting for ever.
        struct OpenOnDrop<'a>(&'a std::path::Path);
        impl Drop for OpenOnDrop<'_> {
            fn drop(&mut self) {
                let _ = std::fs::write(self.0, b"");
            }
        }
        let _open = OpenOnDrop(&gate);
        let repairing = wait_for(&progress, |r| {
            r.items
                .first()
                .is_some_and(|i| i.step == copy::Step::Converting)
        });
        assert_eq!(repairing.line, "Copying: 0 of 2 copied.");
        progress.cancel();
        std::fs::write(&gate, b"").unwrap();
        copying.join().unwrap()
    });

    assert_eq!(report.state, copy::RunState::Cancelled);
    let steps: Vec<copy::Step> = report.items.iter().map(|i| i.step).collect();
    assert_eq!(steps, [copy::Step::Done, copy::Step::NotCopied]);
    assert_eq!(s.on_watch(), ["Music/Damaged/1 hurt.mp3"]);
    assert_eq!(s.temp_files(), Vec::<String>::new());
}

#[test]
fn a_converted_file_that_turns_out_too_big_for_the_free_space_fails_alone() {
    let mut s = setup_with(10_000_000, |share| {
        common::put(share, "Music/Mixed/1.opus", "tagged.opus");
        common::put(share, "Music/Mixed/2.mp3", "untagged.mp3");
    });
    let gate = s.dir.path().join("gate");
    let config = ConvertConfig {
        ffmpeg: Some(common::gated_ffmpeg(s.dir.path(), &gate)),
    };
    s.tools.converter = Converter::find(&config);
    let progress = Progress::new();
    let free = s.free();

    // The copy's plan fits. While the Opus file is converted (nothing is
    // sent yet, and the copy holds the watch) the watch fills up to 5000
    // bytes free: the real MP3 (about 8 kB) then does not fit, the 1388
    // bytes of 2.mp3 do.
    let report = std::thread::scope(|scope| {
        let copying = scope.spawn(|| s.copy_with(&["music:Mixed"], &progress));
        wait_for(&progress, |r| {
            r.items
                .first()
                .is_some_and(|i| i.step == copy::Step::Converting)
        });
        s.watch
            .put_foreign("GARMIN/filler.bin", &vec![0u8; (free - 5000) as usize]);
        std::fs::write(&gate, b"").unwrap();
        copying.join().unwrap()
    });

    assert_eq!(report.state, copy::RunState::Done);
    let files: Vec<(copy::Step, String)> = report.items[0]
        .files
        .iter()
        .map(|f| (f.step, f.why.clone().unwrap_or_default()))
        .collect();
    assert_eq!(files[0].0, copy::Step::Failed);
    assert!(
        files[0]
            .1
            .starts_with("does not fit on the watch once converted: "),
        "{}",
        files[0].1
    );
    assert_eq!(files[1], (copy::Step::Done, String::new()));
    assert_eq!(s.on_watch(), ["Music/Fixture Band/Converted/2.mp3"]);
    assert_eq!(s.temp_files(), Vec::<String>::new());
}

/// The watch takes each file in whole steps of 32 KiB: a converted file
/// whose own bytes would just fit in the free space, but not rounded up to
/// the next 32 KiB, does not fit.
#[test]
fn a_converted_file_fits_only_when_its_size_rounded_up_to_32_kib_fits() {
    let put = |share: &std::path::Path| {
        common::put(share, "Music/Mixed/1.opus", "tagged.opus");
    };
    // The same file converted once before tells its real size.
    let before = setup_with(10_000_000, put);
    before.copy(&["music:Mixed"]);
    let real_size = before.watch_size("Music/Fixture Band/Converted/1.mp3");
    assert_ne!(real_size % (32 * 1024), 0);
    let mut s = setup_with(10_000_000, put);
    let gate = s.dir.path().join("gate");
    let config = ConvertConfig {
        ffmpeg: Some(common::gated_ffmpeg(s.dir.path(), &gate)),
    };
    s.tools.converter = Converter::find(&config);
    let progress = Progress::new();
    let free = s.free();

    // While the file is converted, the watch fills up to exactly its real
    // size free: its own bytes fit, its 32 KiB steps do not.
    let report = std::thread::scope(|scope| {
        let copying = scope.spawn(|| s.copy_with(&["music:Mixed"], &progress));
        struct OpenOnDrop<'a>(&'a std::path::Path);
        impl Drop for OpenOnDrop<'_> {
            fn drop(&mut self) {
                let _ = std::fs::write(self.0, b"");
            }
        }
        let _open = OpenOnDrop(&gate);
        wait_for(&progress, |r| {
            r.items
                .first()
                .is_some_and(|i| i.step == copy::Step::Converting)
        });
        s.watch
            .put_foreign("GARMIN/filler.bin", &vec![0u8; (free - real_size) as usize]);
        std::fs::write(&gate, b"").unwrap();
        copying.join().unwrap()
    });

    let file = &report.items[0].files[0];
    assert_eq!(file.step, copy::Step::Failed);
    let why = file.why.as_deref().unwrap_or_default();
    assert!(
        why.starts_with("does not fit on the watch once converted: "),
        "{why}"
    );
    assert_eq!(s.on_watch(), Vec::<String>::new());
    assert_eq!(s.temp_files(), Vec::<String>::new());
}

#[test]
fn a_temp_file_left_by_a_run_that_was_killed_is_removed_by_the_next_copy() {
    let s = setup();
    // As a run of another process (pid 1 is never this one) left it.
    std::fs::write(s.temp.path().join("gmm-1-0.mp3"), b"left over").unwrap();
    std::fs::write(s.temp.path().join("not-ours.txt"), b"someone else's").unwrap();

    s.copy(&["music:rain.mp3"]);

    assert_eq!(s.temp_files(), ["not-ours.txt"]);
}

#[test]
fn the_sent_copy_of_an_episode_carries_genre_podcast_and_of_a_book_audiobook_while_music_is_sent_as_it_is()
 {
    let s = setup();

    let report = s.copy(&["podcast:Show", "audiobook:Book", "music:rain.mp3"]);

    assert_eq!(report.line, "3 of 3 copied.");
    let episode = s.watch_file("Podcasts/Fixture Show/ep.mp3");
    let untagged_episode = s.watch_file("Podcasts/Fixture Show/chat.mp3");
    let book = s.watch_file("Audiobooks/Fixture Book/01.m4b");
    let track = s.watch_file("Music/Other Band/Second Wind/rain.mp3");
    assert_eq!(common::genre(&episode).as_deref(), Some("Podcast"));
    assert_eq!(
        common::tags(&episode),
        (
            "Episode One".into(),
            "Fixture Host".into(),
            "Fixture Show".into()
        )
    );
    assert_eq!(common::genre(&untagged_episode).as_deref(), Some("Podcast"));
    assert_eq!(common::genre(&book).as_deref(), Some("Audiobook"));
    assert_eq!(
        common::tags(&book),
        (
            "Chapter One".into(),
            "Fixture Author".into(),
            "Fixture Book".into()
        )
    );
    assert_eq!(common::audio_format(&book), "mp4");
    assert_eq!(
        std::fs::read(&track).unwrap(),
        std::fs::read(common::fixture("rain.mp3")).unwrap()
    );
    let share = s.dir.path().join("share");
    for (library_file, fixture) in [
        ("Podcasts/Show/ep.mp3", "episode.mp3"),
        ("Podcasts/Show/chat.mp3", "untagged.mp3"),
        ("Books/Book/01.m4b", "book.m4b"),
    ] {
        assert_eq!(
            std::fs::read(share.join(library_file)).unwrap(),
            std::fs::read(common::fixture(fixture)).unwrap(),
            "{library_file} changed"
        );
    }
    assert_eq!(s.temp_files(), Vec::<String>::new());
}

#[test]
fn an_episode_that_is_converted_gets_genre_podcast_in_the_same_step() {
    let s = setup_with(10_000_000, |share| {
        common::put(share, "Podcasts/Ogg Show/1.ogg", "tagged.ogg");
    });

    let report = s.copy(&["podcast:Ogg Show"]);

    assert_eq!(report.line, "1 of 1 copied.");
    let arrived = s.watch_file("Podcasts/Converted/1.mp3");
    assert_eq!(common::audio_format(&arrived), "mpeg");
    assert_eq!(common::genre(&arrived).as_deref(), Some("Podcast"));
    assert_eq!(
        common::tags(&arrived),
        ("Ogg Song".into(), "Fixture Band".into(), "Converted".into())
    );
}

#[test]
fn the_plan_warns_when_the_copy_takes_the_watch_past_500_audio_files() {
    let s = setup();
    for n in 0..498 {
        s.watch.put_foreign(&format!("Music/Other/{n}.mp3"), b"x");
    }

    let at_500 = s.plan(&["music:Band/First Light"]);
    s.watch.put_foreign("Music/Other/498.mp3", b"x");
    let at_501 = s.plan(&["music:Band/First Light"]);

    assert_eq!(at_500.watch_files_after, 500);
    assert_eq!(at_500.warning, None);
    assert_eq!(at_501.watch_files_after, 501);
    assert_eq!(
        at_501.warning.as_deref(),
        Some("After this copy the watch holds 501 audio files. It may not list more than 500.")
    );
    assert!(at_501.fits);
}

#[test]
fn a_send_the_watch_drops_for_a_name_deleted_before_is_caught_and_retry_uses_a_new_name() {
    let s = setup();
    {
        // Another session sends and deletes a file under the name the copy
        // will want: the copy record knows nothing of it.
        let mut session = s.watch.open();
        let stop = Stop::new();
        let music = common::watch::top_folder(session.as_mut(), "Music");
        let other = session.create_folder(music, "Other Band", &stop).unwrap();
        let album = session.create_folder(other, "Second Wind", &stop).unwrap();
        let file = session
            .send(album, "rain.mp3", 3, &mut &b"abc"[..], &stop)
            .unwrap();
        session.delete(file, &stop).unwrap();
    }

    let first = s.copy(&["music:rain.mp3"]);
    let retried = s.copy(
        &first
            .failed_ids()
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );

    assert_eq!(
        first.items[0].why.as_deref(),
        Some("the file did not arrive on the watch")
    );
    assert_eq!(retried.line, "1 of 1 copied.");
    assert_eq!(s.on_watch(), ["Music/Other Band/Second Wind/rain-2.mp3"]);
}
