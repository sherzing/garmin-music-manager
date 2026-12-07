//! Tests at the Copy seam: picks, a watch and the library in, plan and result
//! out. Each test builds the filter library (see `common::filter_library`) in
//! a temp folder and copies onto a simulated watch.

mod common;

use std::sync::Arc;

use common::watch::{WatchUnderTest, simulated_with_capacity};
use garmin_music_manager::config::LibraryConfig;
use garmin_music_manager::copy::{self, Plan, Progress, Report};
use garmin_music_manager::library::{self, Library};
use garmin_music_manager::store::Store;
use garmin_music_manager::watch::Stop;

/// The filter library in a temp folder, its scan, the state store next to
/// it, and a simulated watch.
struct Setup {
    dir: tempfile::TempDir,
    library: Library,
    store: Arc<Store>,
    watch: WatchUnderTest,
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
    };
    let library = library::scan(&config, None);
    let store = Store::open(&config, None);
    Setup {
        dir,
        library,
        store,
        watch: simulated_with_capacity(capacity),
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
            self.store.kept().copied(),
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
            progress,
        )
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

    // 1472 + 1472 for the album's two tracks, 1459 for the episode.
    assert_eq!(plan.files, 3);
    assert_eq!(plan.bytes, 4403);
    assert_eq!(plan.free, free);
    assert_eq!(plan.free_after, free - 4403);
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
    assert_eq!(plan.bytes, 2944);
    assert_eq!(plan.short_by, 2944 - free);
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
    // 1472 + 1472 + 1467 + 1459 + 3384 + 3275
    assert_eq!(
        report.totals,
        copy::Totals {
            files: 6,
            files_done: 6,
            bytes: 12529,
            bytes_done: 12529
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
                3384
            ),
            (
                "audiobook:Single.m4b".into(),
                "Audiobooks/Single/Single.m4b".into(),
                3275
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
                1459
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

#[test]
fn files_that_need_converting_are_planned_as_such_and_left_out_while_the_rest_copies() {
    let s = setup_with(10_000_000, |share| {
        common::put(share, "Music/Band/First Light/3.flac", "tagged.flac");
    });

    let plan = s.plan(&["music:Band/First Light"]);
    let report = s.copy(&["music:Band/First Light"]);

    assert_eq!(
        (plan.files, plan.bytes, plan.needs_converting),
        (2, 2944, 1)
    );
    let album = &report.items[0];
    assert_eq!(album.step, copy::Step::Done);
    let flac = album
        .files
        .iter()
        .find(|f| f.id.ends_with("3.flac"))
        .unwrap();
    assert_eq!(flac.step, copy::Step::NeedsConverting);
    assert_eq!(
        report.line,
        "1 of 1 copied. 1 file needs converting and was left out: converting comes in a later version."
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
        "Nothing copied. 1 file needs converting and was left out: converting comes in a later version."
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
    // rain.mp3 and ep.mp3 arrive, the book's file is cut off after 1000 bytes.
    s.watch.sim().unplug_after_bytes(1467 + 1459 + 1000);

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
