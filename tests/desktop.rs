//! Tests at the seam of the desktop app without its window
//! (`garmin_music_manager::desktop`): it is started with a temp config and
//! a simulated watch, and observed from outside, over HTTP and through the
//! simulated watch, the way the window program and the page see it.

mod common;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use garmin_music_manager::desktop::{self, Desktop, Event, MayQuit, Opened, Options};
use garmin_music_manager::watch::Watch;
use garmin_music_manager::watch::simulated::SimulatedWatch;
use serde_json::{Value, json};

/// A port no program listens on now.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The options the tests start with: folders in `dir`, quick looks at the
/// watch, and `port` preferred.
fn options(dir: &Path, port: u16) -> Options {
    Options {
        port,
        places: common::places(dir),
        timing: common::fast_watch_timing(),
        log: garmin_music_manager::Log::stderr(),
    }
}

/// A simulated watch in `dir/watch`, and a maker of watches over it that
/// counts how often it was asked for one.
fn watch_maker(
    dir: &Path,
) -> (
    SimulatedWatch,
    Arc<AtomicUsize>,
    impl Fn() -> Box<dyn Watch> + Send + Sync + 'static,
) {
    let watch = SimulatedWatch::with_capacity(&dir.join("watch"), 10_000_000).unwrap();
    let made = Arc::new(AtomicUsize::new(0));
    let (switches, counter) = (watch.clone(), made.clone());
    let make = move || -> Box<dyn Watch> {
        counter.fetch_add(1, Ordering::SeqCst);
        Box::new(watch.clone())
    };
    (switches, made, make)
}

/// The events the window program would get, collected.
fn events() -> (
    Arc<Mutex<Vec<Event>>>,
    impl Fn(Event) + Send + Sync + 'static,
) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = seen.clone();
    (seen, move |event| kept.lock().unwrap().push(event))
}

/// Writes `text` as the config file in `dir` and gives its path.
fn config(dir: &Path, text: &str) -> PathBuf {
    let path = dir.join("config.toml");
    std::fs::write(&path, text).unwrap();
    path
}

/// A `[server]` part naming a port nothing listens on, so no test looks
/// at the default port 8377 for a terminal version.
fn quiet_server() -> String {
    format!("[server]\nport = {}\n", free_port())
}

/// The desktop app started, or a panic naming what it did instead.
fn started(opened: Result<Opened, String>) -> Desktop {
    match opened {
        Ok(Opened::Started(desktop)) => *desktop,
        Ok(other) => panic!("not started: {other:?}"),
        Err(error) => panic!("not started: {error}"),
    }
}

/// The port of a URL such as `http://localhost:8377/`.
fn port_of(url: &str) -> u16 {
    url.strip_prefix("http://localhost:")
        .and_then(|rest| rest.strip_suffix('/'))
        .unwrap_or_else(|| panic!("not a localhost URL: {url}"))
        .parse()
        .unwrap()
}

/// One HTTP request to this computer's `port`, the way the page in the
/// window sends it (Host `localhost:<port>`). Gives the status and the JSON
/// body (`Null` when it is not JSON).
fn http(port: u16, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("no status line: {response}"));
    let body = response.split_once("\r\n\r\n").map_or("", |(_, b)| b);
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

fn get(port: u16, path: &str) -> (u16, Value) {
    http(port, "GET", path, None)
}

fn post(port: u16, path: &str, body: Value) -> (u16, Value) {
    http(port, "POST", path, Some(body))
}

/// Asks `path` on `port` until `wanted` holds (10 s at most), and gives
/// the last answer.
fn wait_for(port: u16, path: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let (_, body) = get(port, path);
        if wanted(&body) {
            return body;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "not reached within 10 s on {path}: {body}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Spec WA2: the desktop app answers on this computer only and takes the
/// port it prefers, whatever the config names for the terminal version.
#[test]
fn the_desktop_app_listens_on_this_computer_only_on_its_port_whatever_the_config_names() {
    let dir = tempfile::tempdir().unwrap();
    let terminal_port = free_port();
    let config = config(
        dir.path(),
        &format!(
            "[server]\naddress = \"0.0.0.0\"\nport = {terminal_port}\nnames = [\"music.example\"]\n"
        ),
    );
    let preferred = free_port();
    let (_watch, _made, make) = watch_maker(dir.path());
    let (_events, on_event) = events();

    let desktop = started(desktop::open(
        &config,
        make,
        options(dir.path(), preferred),
        on_event,
    ));
    let url = desktop.url();
    let address = desktop.listen_address();
    let (code, status) = get(port_of(&url), "/api/status");
    desktop.quit();

    assert_eq!(url, format!("http://localhost:{preferred}/"));
    assert_eq!(address, SocketAddr::from(([127, 0, 0, 1], preferred)));
    assert_eq!(code, 200, "{status}");
    assert_eq!(status["config"]["found"], true);
    assert!(TcpStream::connect(("127.0.0.1", terminal_port)).is_err());
}

/// Spec WA2: with its port taken by another program, the desktop app takes
/// a free one.
#[test]
fn with_its_port_taken_the_desktop_app_takes_a_free_port() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), &quiet_server());
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let preferred = taken.local_addr().unwrap().port();
    let (_watch, _made, make) = watch_maker(dir.path());
    let (_events, on_event) = events();

    let desktop = started(desktop::open(
        &config,
        make,
        options(dir.path(), preferred),
        on_event,
    ));
    let port = port_of(&desktop.url());
    let (code, _) = get(port, "/api/status");
    desktop.quit();

    assert_ne!(port, preferred);
    assert_eq!(code, 200);
}

/// A terminal version (`gmm serve`) started from the config file at
/// `config`, serving on its own runtime until that is dropped.
fn terminal_version(dir: &Path, config: &Path) -> tokio::runtime::Runtime {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let app = garmin_music_manager::App::with_places(
        config,
        SimulatedWatch::new(&dir.join("terminal watch")).unwrap(),
        common::places(dir),
    )
    .unwrap();
    let server = runtime.block_on(app.bind()).unwrap();
    runtime.spawn(server.run_until(std::future::pending()));
    runtime
}

/// Spec WA4: with the terminal version already serving on this computer,
/// the desktop app shows that one and starts no core of its own.
#[test]
fn with_the_terminal_version_running_here_the_desktop_app_shows_that_one() {
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = config(
        dir.path(),
        &format!("[server]\naddress = \"127.0.0.1\"\nport = {port}\n"),
    );
    let _terminal = terminal_version(dir.path(), &config);
    let (_watch, made, make) = watch_maker(dir.path());
    let (_events, on_event) = events();

    let opened = desktop::open(&config, make, options(dir.path(), free_port()), on_event);

    match opened {
        Ok(Opened::Attached { url, .. }) => assert_eq!(url, format!("http://localhost:{port}/")),
        other => panic!("not attached: {other:?}"),
    }
    assert_eq!(made.load(Ordering::SeqCst), 0, "a second core was started");
    assert_eq!(get(port, "/api/status").0, 200);
}

/// Spec WA3 with WA4: while the window shows the terminal version, a second
/// start still opens no second window: the first is asked to come to the
/// front. Once the first is closed, a start shows the terminal version again.
#[test]
fn while_the_window_shows_the_terminal_version_a_second_start_brings_it_to_the_front() {
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = config(
        dir.path(),
        &format!("[server]\naddress = \"127.0.0.1\"\nport = {port}\n"),
    );
    let _terminal = terminal_version(dir.path(), &config);
    let (_watch, _made, make) = watch_maker(dir.path());
    let (first_events, on_event) = events();
    let first = desktop::open(&config, make, options(dir.path(), free_port()), on_event);
    assert!(
        matches!(first, Ok(Opened::Attached { .. })),
        "not attached: {first:?}"
    );
    let (_watch, _made, make_again) = watch_maker(dir.path());
    let (second_events, on_second_event) = events();

    let second = desktop::open(
        &config,
        make_again,
        options(dir.path(), free_port()),
        on_second_event,
    );

    assert!(
        matches!(second, Ok(Opened::AlreadyOpen)),
        "a second window: {second:?}"
    );
    wait_for_event(&first_events, &Event::ToTheFront);
    assert!(second_events.lock().unwrap().is_empty());

    drop(first);
    let (_watch, _made, make_third) = watch_maker(dir.path());
    let (_events, on_third_event) = events();
    let third = desktop::open(
        &config,
        make_third,
        options(dir.path(), free_port()),
        on_third_event,
    );
    assert!(
        matches!(third, Ok(Opened::Attached { .. })),
        "not attached after the first window closed: {third:?}"
    );
}

/// An address of this computer on a network, not loopback: the one it
/// would send from to a documentation address (no packet is sent).
fn network_address() -> Option<std::net::IpAddr> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then_some(ip)
}

/// Spec WA4: a terminal version that listens beyond this computer is not
/// shown in the window and no second core is started; the window program
/// is told where it runs, to tell the user to stop it or use a browser.
#[test]
fn with_the_terminal_version_running_on_the_network_the_desktop_app_says_so() {
    let Some(ip) = network_address() else {
        println!("NOT RUN: this computer has no network address");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let port = free_port();
    let config = config(
        dir.path(),
        &format!("[server]\naddress = \"{ip}\"\nport = {port}\n"),
    );
    let _terminal = terminal_version(dir.path(), &config);
    let (_watch, made, make) = watch_maker(dir.path());
    let (_events, on_event) = events();

    let opened = desktop::open(&config, make, options(dir.path(), free_port()), on_event);

    match opened {
        Ok(Opened::TerminalOnNetwork { url }) => {
            assert_eq!(url, format!("http://{}/", SocketAddr::new(ip, port)))
        }
        other => panic!("not told: {other:?}"),
    }
    assert_eq!(made.load(Ordering::SeqCst), 0, "a second core was started");
}

/// Waits until `events` holds `wanted` (5 s at most).
fn wait_for_event(events: &Mutex<Vec<Event>>, wanted: &Event) {
    let start = Instant::now();
    while !events.lock().unwrap().contains(wanted) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "no {wanted:?} within 5 s; seen: {:?}",
            events.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Spec WA3: a second start for the same config opens no second app; the
/// first one is asked to come to the front.
#[test]
fn a_second_start_opens_no_second_app_and_brings_the_first_to_the_front() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), &quiet_server());
    let (_watch, made, make) = watch_maker(dir.path());
    let (first_events, on_event) = events();
    let first = started(desktop::open(
        &config,
        make,
        options(dir.path(), free_port()),
        on_event,
    ));
    let (_watch, made_again, make_again) = watch_maker(dir.path());
    let (second_events, on_second_event) = events();

    let second = desktop::open(
        &config,
        make_again,
        options(dir.path(), free_port()),
        on_second_event,
    );

    assert!(matches!(second, Ok(Opened::AlreadyOpen)), "{second:?}");
    wait_for_event(&first_events, &Event::ToTheFront);
    assert_eq!(made.load(Ordering::SeqCst), 1);
    assert_eq!(made_again.load(Ordering::SeqCst), 0);
    assert!(second_events.lock().unwrap().is_empty());
    first.quit();
}

/// Spec WA3: a lock file left by an app that crashed does not block a
/// start. The system drops a lock with its process, so what is left is the
/// file with the old URL in it.
#[test]
fn a_lock_file_left_by_a_crashed_app_does_not_block_a_start() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), &quiet_server());
    let left = free_port();
    std::fs::write(
        dir.path().join("config.toml.lock"),
        format!("http://localhost:{left}/"),
    )
    .unwrap();
    let (_watch, _made, make) = watch_maker(dir.path());
    let (_events, on_event) = events();

    let opened = desktop::open(&config, make, options(dir.path(), free_port()), on_event);

    let desktop = started(opened);
    assert_eq!(get(port_of(&desktop.url()), "/api/status").0, 200);
    desktop.quit();
}

/// The desktop app over the filter library (see `common::filter_library`)
/// and the simulated watch in `dir/watch`, scanned and holding the watch.
fn started_over_the_library(dir: &Path) -> (Desktop, SimulatedWatch, u16) {
    let text = format!("{}{}", common::filter_library(dir), quiet_server());
    let config = config(dir, &text);
    let (watch, _made, make) = watch_maker(dir);
    let (_events, on_event) = events();
    let desktop = started(desktop::open(
        &config,
        make,
        options(dir, free_port()),
        on_event,
    ));
    let port = port_of(&desktop.url());
    wait_for(port, "/api/status", |s| {
        s["scan"]["scans_finished"] == 1 && s["watch"]["state"] == "plugged_in"
    });
    (desktop, watch, port)
}

/// Starts a copy of `ids` and waits until it sends its first file.
fn copy_caught_mid_file(port: u16, watch: &SimulatedWatch, ids: &[&str]) {
    watch.hold_sends(true);
    let (code, copy) = post(port, "/api/copy", json!({ "ids": ids }));
    assert_eq!(code, 202, "{copy}");
    wait_for(port, "/api/copy", |c| {
        c["items"][0]["files"][0]["step"] == "copying"
    });
}

/// Spec WA5: with nothing running the app may quit at once; while a copy
/// runs, the window asks first.
#[test]
fn the_app_may_quit_at_once_unless_a_copy_runs() {
    let dir = tempfile::tempdir().unwrap();
    let (desktop, watch, port) = started_over_the_library(dir.path());
    let idle = desktop.may_quit();

    copy_caught_mid_file(port, &watch, &["music:rain.mp3"]);
    let copying = desktop.may_quit();
    watch.hold_sends(false);
    wait_for(port, "/api/copy", |c| c["state"] != "running");
    let after = desktop.may_quit();
    desktop.quit();

    assert_eq!(idle, MayQuit::Yes);
    assert_eq!(
        copying,
        MayQuit::Ask("A copy is running. Quit and stop it?".to_string())
    );
    assert_eq!(after, MayQuit::Yes);
}

/// Copies `ids` to the end.
fn copied(port: u16, ids: &[&str]) {
    let (code, copy) = post(port, "/api/copy", json!({ "ids": ids }));
    assert_eq!(code, 202, "{copy}");
    let ended = wait_for(port, "/api/copy", |c| c["state"] != "running");
    assert_eq!(ended["state"], "done", "{ended}");
}

/// Spec WA5, WA6: quit stops a running copy the way an unplug would (what
/// was sent stays) and lets go of the watch before it returns.
#[test]
fn quit_stops_a_running_copy_and_lets_go_of_the_watch() {
    let dir = tempfile::tempdir().unwrap();
    let (desktop, watch, port) = started_over_the_library(dir.path());
    copied(port, &["music:rain.mp3"]);
    copy_caught_mid_file(port, &watch, &["music:Band/First Light"]);

    let start = Instant::now();
    desktop.quit();
    let took = start.elapsed();
    let still_held = watch.is_held();
    watch.hold_sends(false);

    assert!(!still_held, "the watch is still held after quit");
    assert!(took < Duration::from_secs(3), "quit took {took:?}");
    assert!(
        dir.path()
            .join("watch/Music/Other Band/Second Wind/rain.mp3")
            .exists()
    );
}

/// Spec WA5, WA6: while a removal runs the window asks first; quit stops it
/// the way an unplug would and lets go of the watch.
#[test]
fn while_a_removal_runs_the_app_asks_first_and_quit_stops_it() {
    let dir = tempfile::tempdir().unwrap();
    let (desktop, watch, port) = started_over_the_library(dir.path());
    copied(port, &["music:Band/First Light"]);
    let ids = ["music:Band/First Light"];
    let (code, plan) = post(port, "/api/remove/plan", json!({ "ids": ids }));
    assert_eq!(code, 200, "{plan}");
    watch.hold_deletes(true);
    let (code, removal) = post(
        port,
        "/api/remove",
        json!({ "ids": ids, "key": plan["key"] }),
    );
    assert_eq!(code, 202, "{removal}");
    while !watch.holding_a_delete() {
        std::thread::sleep(Duration::from_millis(2));
    }

    let removing = desktop.may_quit();
    desktop.quit();
    let still_held = watch.is_held();
    watch.hold_deletes(false);

    assert_eq!(
        removing,
        MayQuit::Ask("A removal is running. Quit and stop it?".to_string())
    );
    assert!(!still_held, "the watch is still held after quit");
}

/// For the change of folders (next task): the core starts afresh from the
/// config file in place, on the same port, and the window is told to load
/// the page again.
#[test]
fn a_restart_reads_the_config_file_again_and_serves_on_the_same_port() {
    let dir = tempfile::tempdir().unwrap();
    let server = quiet_server();
    let config = config(dir.path(), &server);
    let (watch, made, make) = watch_maker(dir.path());
    let (seen, on_event) = events();
    let mut desktop = started(desktop::open(
        &config,
        make,
        options(dir.path(), free_port()),
        on_event,
    ));
    let url = desktop.url();
    let music = dir.path().join("music");
    std::fs::create_dir_all(&music).unwrap();
    std::fs::write(
        &config,
        format!(
            "{}{server}",
            common::library_config(Some(&music), None, None)
        ),
    )
    .unwrap();

    let restarted = desktop.restart();
    let status = wait_for(port_of(&desktop.url()), "/api/status", |s| {
        s["watch"]["state"] == "plugged_in"
    });
    let new_url = desktop.url();
    desktop.quit();

    assert_eq!(restarted, Ok(()));
    assert_eq!(new_url, url);
    assert_eq!(
        status["library"]["music"][0]["path"],
        music.to_str().unwrap()
    );
    assert_eq!(made.load(Ordering::SeqCst), 2);
    assert!(!watch.is_held());
    assert_eq!(*seen.lock().unwrap(), [Event::PageMoved(url)]);
}

/// A watch whose open never comes back: a stuck USB call.
struct StuckWatch;

impl Watch for StuckWatch {
    fn open(
        &self,
        _limits: garmin_music_manager::watch::Limits,
    ) -> Result<
        Box<dyn garmin_music_manager::watch::Session>,
        garmin_music_manager::watch::WatchError,
    > {
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

/// Spec WA6: quitting never hangs on a stuck watch; the wait for it to let
/// go is bounded (5 s).
#[test]
fn quit_does_not_hang_on_a_stuck_watch() {
    let dir = tempfile::tempdir().unwrap();
    let config = config(dir.path(), &quiet_server());
    let (_events, on_event) = events();
    let desktop = started(desktop::open(
        &config,
        || -> Box<dyn Watch> { Box::new(StuckWatch) },
        options(dir.path(), free_port()),
        on_event,
    ));
    std::thread::sleep(Duration::from_millis(50));

    let (done, quit) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        desktop.quit();
        let _ = done.send(());
    });

    assert!(
        quit.recv_timeout(Duration::from_secs(10)).is_ok(),
        "quit did not return within 10 s"
    );
}
