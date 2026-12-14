//! Tests at the HTTP API seam for the app's log: the lines it writes about
//! the watch and about copies. The app runs with a log that collects its
//! lines instead of writing them to stderr.

mod common;

use std::path::Path;
use std::sync::{Arc, Mutex};

use common::{
    fast_watch_timing, filter_library, get_json, places, post_body, wait_for_scan, wait_for_watch,
};
use garmin_music_manager::watch::simulated::SimulatedWatch;
use garmin_music_manager::watch::{Limits, OnUsbNow, Session, Watch, WatchError};
use garmin_music_manager::{App, Log};
use serde_json::json;

/// The app over the filter library and `watch`, with a log that collects
/// its lines.
fn start_logged(dir: &Path, watch: impl Watch) -> (App, Log) {
    let config = dir.join("config.toml");
    std::fs::write(&config, filter_library(dir)).unwrap();
    let log = Log::collecting();
    let app = App::with_log(
        &config,
        watch,
        places(dir),
        fast_watch_timing(),
        log.clone(),
    )
    .unwrap();
    (app, log)
}

/// The collected lines that start with `start`.
fn lines_starting(log: &Log, start: &str) -> Vec<String> {
    log.lines()
        .into_iter()
        .filter(|l| l.starts_with(start))
        .collect()
}

/// Polls `GET /api/copy` until the copy is no longer running.
async fn wait_for_copy_end(app: &App) -> serde_json::Value {
    for _ in 0..1000 {
        let (_, copy) = get_json(app, "/api/copy").await;
        if copy["state"] != "running" {
            return copy;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the copy did not end within 10 s");
}

#[tokio::test]
async fn a_copy_writes_a_line_when_it_starts_and_one_with_its_result_when_it_ends() {
    let dir = tempfile::tempdir().unwrap();
    let watch = SimulatedWatch::with_capacity(&dir.path().join("watch"), 10_000_000).unwrap();
    let (app, log) = start_logged(dir.path(), watch);
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;

    let (code, _) = post_body(
        &app,
        "/api/copy",
        json!({ "ids": ["music:Band/First Light", "audiobook:Book"] }),
    )
    .await;
    wait_for_copy_end(&app).await;

    assert_eq!(code, 202);
    assert_eq!(
        lines_starting(&log, "gmm: copy "),
        [
            "gmm: copy started: 2 item(s), 3 file(s), 0 list(s)",
            "gmm: copy ended: 2 of 2 copied.",
        ]
    );
}

#[tokio::test]
async fn a_copy_that_is_refused_writes_the_reason_the_page_is_given() {
    let dir = tempfile::tempdir().unwrap();
    let (app, log) = start_logged(dir.path(), garmin_music_manager::watch::NoWatch);
    wait_for_scan(&app).await;

    let (code, body) = post_body(&app, "/api/copy", json!({ "ids": ["audiobook:Book"] })).await;
    let (retry_code, retry) = post_body(&app, "/api/copy/retry", json!({})).await;

    assert_eq!(code, 409);
    assert_eq!(body["error"], "Plug in the watch to copy.");
    assert_eq!(retry_code, 409, "{retry}");
    assert_eq!(
        lines_starting(&log, "gmm: copy "),
        [
            "gmm: copy refused: Plug in the watch to copy.".to_string(),
            format!("gmm: copy refused: {}", retry["error"].as_str().unwrap()),
        ]
    );
}

#[tokio::test]
async fn a_copy_broken_by_an_unplug_ends_with_its_result_and_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let watch = SimulatedWatch::with_capacity(&dir.path().join("watch"), 10_000_000).unwrap();
    let switches = watch.clone();
    let (app, log) = start_logged(dir.path(), watch);
    wait_for_scan(&app).await;
    wait_for_watch(&app, "plugged_in").await;
    // rain.mp3 arrives; the book's file is cut off after 1000 bytes.
    switches.unplug_after_bytes(1467 + 1000);

    post_body(
        &app,
        "/api/copy",
        json!({ "ids": ["music:rain.mp3", "audiobook:Book", "podcast:Show/ep.mp3"] }),
    )
    .await;
    wait_for_copy_end(&app).await;

    assert_eq!(
        lines_starting(&log, "gmm: copy "),
        [
            "gmm: copy started: 3 item(s), 3 file(s), 0 list(s)",
            // It waits for the watch first (D-81); the watch is not back in
            // time.
            "gmm: copy waiting: the connection to the watch broke (1 of 3)",
            "gmm: copy ended: 1 of 3 copied. The watch was unplugged.",
        ]
    );
}

#[tokio::test]
async fn a_held_watch_that_is_unplugged_writes_the_unplugged_line_once() {
    let dir = tempfile::tempdir().unwrap();
    let watch = SimulatedWatch::with_capacity(&dir.path().join("watch"), 10_000_000).unwrap();
    let switches = watch.clone();
    let (app, log) = start_logged(dir.path(), watch);
    wait_for_watch(&app, "plugged_in").await;

    switches.unplug();
    wait_for_watch(&app, "unplugged").await;
    // Several more looks at a watch that is not there.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    let watch_lines: Vec<String> = log
        .lines()
        .into_iter()
        .filter(|l| !l.starts_with("gmm: copy "))
        .collect();
    assert_eq!(
        watch_lines.last().map(String::as_str),
        Some("gmm: the watch was unplugged"),
        "{watch_lines:?}"
    );
    assert_eq!(
        lines_starting(&log, "gmm: the watch was unplugged").len(),
        1,
        "{watch_lines:?}"
    );
    assert!(
        watch_lines[0].starts_with("gmm: watch plugged in: Simulated watch, 0 audio files"),
        "no USB part for a simulated watch: {watch_lines:?}"
    );
}

/// A simulated watch that reports a USB listing the test sets, as the real
/// watch's code reads one from the system.
#[derive(Clone)]
struct WithUsb {
    sim: SimulatedWatch,
    usb: Arc<Mutex<OnUsbNow>>,
}

impl WithUsb {
    fn new(dir: &Path, usb: OnUsbNow) -> WithUsb {
        WithUsb {
            sim: SimulatedWatch::with_capacity(&dir.join("watch"), 10_000_000).unwrap(),
            usb: Arc::new(Mutex::new(usb)),
        }
    }

    fn show(&self, usb: OnUsbNow) {
        *self.usb.lock().unwrap() = usb;
    }
}

impl Watch for WithUsb {
    fn open(&self, limits: Limits) -> Result<Box<dyn Session>, WatchError> {
        self.sim.open(limits)
    }

    fn on_usb_now(&self) -> Option<OnUsbNow> {
        Some(self.usb.lock().unwrap().clone())
    }
}

fn garmin(product_id: u16, offers_mtp: bool, description: &str) -> OnUsbNow {
    OnUsbNow::Garmin {
        product_id,
        offers_mtp,
        description: description.into(),
    }
}

/// Waits until the log has a line that starts with `start` (5 s at most).
async fn wait_for_line(log: &Log, start: &str) {
    for _ in 0..250 {
        if log.lines().iter().any(|l| l.starts_with(start)) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("no line {start:?} within 5 s: {:?}", log.lines());
}

const NOT_OFFERING: &str = "gmm: a Garmin watch is plugged in but not offering its music storage";

#[tokio::test]
async fn a_watch_not_offering_its_storage_is_described_as_on_usb_and_again_when_that_changes() {
    let dir = tempfile::tempdir().unwrap();
    let starting = r#"091e:0003 "?"; interfaces: ff"#;
    let other_mode = r#"091e:0003 "?"; interfaces: ff, 08"#;
    let watch = WithUsb::new(dir.path(), garmin(0x0003, false, starting));
    watch.sim.not_offering_even_when_woken();
    let (app, log) = start_logged(dir.path(), watch.clone());
    wait_for_watch(&app, "not_offering").await;
    // More looks, the listing unchanged.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    watch.show(garmin(0x0003, false, other_mode));
    wait_for_line(&log, &format!("{NOT_OFFERING} (on USB: {other_mode})")).await;
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    assert_eq!(
        lines_starting(&log, NOT_OFFERING),
        [
            format!("{NOT_OFFERING} (on USB: {starting})"),
            format!("{NOT_OFFERING} (on USB: {other_mode})"),
        ]
    );
}

#[tokio::test]
async fn a_watch_plugged_in_names_its_product_and_a_lost_one_says_what_usb_shows_then() {
    let dir = tempfile::tempdir().unwrap();
    let offering = garmin(
        0x50a1,
        true,
        r#"091e:50a1 "tactix 8"; interfaces: ff "MTP""#,
    );
    let watch = WithUsb::new(dir.path(), offering.clone());
    let (app, log) = start_logged(dir.path(), watch.clone());
    wait_for_watch(&app, "plugged_in").await;

    watch.show(OnUsbNow::Gone);
    watch.sim.unplug();
    wait_for_watch(&app, "unplugged").await;
    watch.show(offering);
    watch.sim.plug_in();
    wait_for_watch(&app, "plugged_in").await;
    watch.show(garmin(0x0003, false, r#"091e:0003 "?"; interfaces: ff"#));
    watch.sim.stop_answering(true);
    wait_for_line(&log, "gmm: the watch stopped answering").await;

    let plugged_in = "gmm: watch plugged in: Simulated watch, 0 audio files; on USB: 091e:50a1";
    assert_eq!(
        log.lines(),
        [
            plugged_in,
            "gmm: the watch was unplugged (gone from USB)",
            plugged_in,
            "gmm: the watch stopped answering; let go of it (still on USB, not offering MTP)",
        ]
    );
}
