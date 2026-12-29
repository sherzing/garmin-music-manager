//! Tests of choosing the library folders on the page (spec WS2 to WS8), at
//! the HTTP seam: the desktop core is started with `desktop::open` (temp
//! config, simulated watch, a stand-in for the folder dialog), the terminal
//! version with `App`, and both are observed over HTTP and on disk.

mod common;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use garmin_music_manager::desktop::{self, ChooseFolder, Desktop, Opened, Options};
use garmin_music_manager::watch::simulated::SimulatedWatch;
use garmin_music_manager::watch::{
    Handle, Object, Refusal, Session, Space, Stop, Watch, WatchError,
};
use serde_json::{Value, json};

/// A port no program listens on now.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A `[server]` part naming a port nothing listens on, so the desktop app
/// finds no terminal version to show instead.
fn quiet_server() -> String {
    format!("[server]\nport = {}\n", free_port())
}

/// The folder dialog's stand-in: gives `answer`, and notes each start
/// folder it was opened on.
fn dialog(answer: Option<PathBuf>) -> (ChooseFolder, Arc<Mutex<Vec<PathBuf>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let noted = asked.clone();
    let choose: ChooseFolder = Arc::new(move |start: &Path| {
        noted.lock().unwrap().push(start.to_path_buf());
        answer.clone()
    });
    (choose, asked)
}

/// The desktop app for the config file at `config` (which may not exist),
/// with home and cache folders in `dir`, the simulated watch in
/// `dir/watch`, and `choose` as the folder dialog.
fn open(dir: &Path, config: &Path, choose: Option<ChooseFolder>) -> (Desktop, SimulatedWatch, u16) {
    let (desktop, watch, port, _opens) = open_counting_opens(dir, config, choose);
    (desktop, watch, port)
}

/// The simulated watch, counting how often a session is opened on it.
/// While `refuse_a_list` is set, the next listing in a session is refused
/// with a general error (and the switch is cleared); the session goes on.
struct Counted {
    watch: SimulatedWatch,
    opens: Arc<AtomicUsize>,
    refuse_a_list: Arc<AtomicBool>,
}

impl Watch for Counted {
    fn open(
        &self,
        limits: garmin_music_manager::watch::Limits,
    ) -> Result<Box<dyn Session>, WatchError> {
        self.opens.fetch_add(1, Ordering::SeqCst);
        let inner = self.watch.open(limits)?;
        Ok(Box::new(RefusingAList {
            inner,
            refuse: self.refuse_a_list.clone(),
        }))
    }

    fn is_simulated(&self) -> bool {
        true
    }
}

/// A session that hands every call on, but refuses one listing when told.
struct RefusingAList {
    inner: Box<dyn Session>,
    refuse: Arc<AtomicBool>,
}

impl Session for RefusingAList {
    fn name(&self) -> String {
        self.inner.name()
    }

    fn space(&mut self, stop: &Stop) -> Result<Space, WatchError> {
        self.inner.space(stop)
    }

    fn list(&mut self, folder: Handle, stop: &Stop) -> Result<Vec<Object>, WatchError> {
        if self.refuse.swap(false, Ordering::SeqCst) {
            return Err(WatchError::Refused(Refusal::Other(
                "General error".to_string(),
            )));
        }
        self.inner.list(folder, stop)
    }

    fn create_folder(
        &mut self,
        parent: Handle,
        name: &str,
        stop: &Stop,
    ) -> Result<Handle, WatchError> {
        self.inner.create_folder(parent, name, stop)
    }

    fn send(
        &mut self,
        parent: Handle,
        name: &str,
        size: u64,
        data: &mut dyn std::io::Read,
        stop: &Stop,
    ) -> Result<Handle, WatchError> {
        self.inner.send(parent, name, size, data, stop)
    }

    fn delete(&mut self, object: Handle, stop: &Stop) -> Result<(), WatchError> {
        self.inner.delete(object, stop)
    }

    fn read(
        &mut self,
        object: Handle,
        out: &mut dyn std::io::Write,
        stop: &Stop,
    ) -> Result<(), WatchError> {
        self.inner.read(object, out, stop)
    }
}

/// Like [`open`], with how often a session was opened on the watch.
fn open_counting_opens(
    dir: &Path,
    config: &Path,
    choose: Option<ChooseFolder>,
) -> (Desktop, SimulatedWatch, u16, Arc<AtomicUsize>) {
    let (desktop, watch, port, opens, _refuse) = open_with_switches(dir, config, choose);
    (desktop, watch, port, opens)
}

/// Like [`open`], with how often a session was opened on the watch and
/// the switch that refuses the next listing.
fn open_with_switches(
    dir: &Path,
    config: &Path,
    choose: Option<ChooseFolder>,
) -> (
    Desktop,
    SimulatedWatch,
    u16,
    Arc<AtomicUsize>,
    Arc<AtomicBool>,
) {
    let watch = SimulatedWatch::with_capacity(&dir.join("watch"), 10_000_000).unwrap();
    let opens = Arc::new(AtomicUsize::new(0));
    let refuse_a_list = Arc::new(AtomicBool::new(false));
    let (maker, counter, refuse) = (watch.clone(), opens.clone(), refuse_a_list.clone());
    let options = Options {
        port: free_port(),
        places: common::places(dir),
        timing: common::fast_watch_timing(),
        log: garmin_music_manager::Log::stderr(),
        choose_folder: choose,
        // Some of these tests start with no config file: a terminal
        // version that runs on this computer must not take them over.
        look_for_terminal_version: false,
    };
    let opened = desktop::open(
        config,
        move || -> Box<dyn Watch> {
            Box::new(Counted {
                watch: maker.clone(),
                opens: counter.clone(),
                refuse_a_list: refuse.clone(),
            })
        },
        options,
        |_| {},
    );
    let desktop = match opened {
        Ok(Opened::Started(desktop)) => *desktop,
        Ok(other) => panic!("not started: {other:?}"),
        Err(error) => panic!("not started: {error}"),
    };
    let port = desktop
        .url()
        .strip_prefix("http://localhost:")
        .and_then(|rest| rest.strip_suffix('/'))
        .unwrap()
        .parse()
        .unwrap();
    (desktop, watch, port, opens, refuse_a_list)
}

/// One HTTP request to this computer's `port`, the way the page in the
/// window sends it. Gives the status and the JSON body (`Null` when it is
/// not JSON).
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

/// Spec WS1, WS2: on a first start with no config file, the desktop app
/// says setup is needed, offers the change and the dialog, and suggests
/// `~/Music` when that folder exists.
#[test]
fn on_a_first_start_with_no_config_file_the_desktop_app_asks_for_the_folders() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("home/Music")).unwrap();
    let config = dir.path().join("config/garmin-music-manager/config.toml");
    let (choose, _asked) = dialog(None);
    let (desktop, _watch, port) = open(dir.path(), &config, Some(choose));

    let (code, folders) = get(port, "/api/folders");
    desktop.quit();

    assert_eq!(code, 200, "{folders}");
    assert_eq!(folders["offered"], true, "{folders}");
    assert_eq!(folders["needs_setup"], true, "{folders}");
    assert_eq!(folders["can_choose"], true, "{folders}");
    assert_eq!(folders["suggested_music"], "~/Music", "{folders}");
    assert_eq!(folders["config_file"], config.to_str().unwrap());
    for kind in ["music", "podcasts", "audiobooks", "playlists"] {
        assert_eq!(folders[kind], json!([]), "{kind}: {folders}");
    }
    assert_eq!(folders["not_now"], Value::Null, "{folders}");
}

/// Spec WS8: the terminal version does not offer the change. It lists its
/// folders as written and says where to edit them.
#[tokio::test]
async fn the_terminal_version_does_not_offer_the_change_and_names_the_config_file() {
    let dir = tempfile::tempdir().unwrap();
    let app = common::start(dir.path(), "[library]\nmusic = [\"~/Music\"]\n");
    let config = dir.path().join("config.toml");

    let (code, folders) = common::get_json(&app, "/api/folders").await;

    assert_eq!(code, 200, "{folders}");
    assert_eq!(folders["offered"], false, "{folders}");
    assert_eq!(folders["can_choose"], false, "{folders}");
    assert_eq!(folders["needs_setup"], false, "{folders}");
    assert_eq!(folders["music"], json!(["~/Music"]), "{folders}");
    assert_eq!(
        folders["note"],
        format!(
            "This version does not change the folders. Edit [library] in {}, then start it again.",
            config.display()
        ),
        "{folders}"
    );
}

/// Spec WS8: the terminal version refuses a change of folders and a folder
/// dialog with the line naming its config file, and writes nothing.
#[tokio::test]
async fn the_terminal_version_refuses_a_change_of_folders_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let text = "[library]\nmusic = [\"~/Music\"]\n";
    let app = common::start(dir.path(), text);
    let config = dir.path().join("config.toml");
    let music = dir.path().join("other music");
    std::fs::create_dir(&music).unwrap();
    let line = format!(
        "This version does not change the folders. Edit [library] in {}, then start it again.",
        config.display()
    );

    let (code, refused) = common::post_body(
        &app,
        "/api/folders",
        json!({ "music": [music.to_str().unwrap()] }),
    )
    .await;
    let (choose_code, choose_refused) =
        common::post_body(&app, "/api/folders/choose", json!({})).await;

    assert_eq!(code, 403, "{refused}");
    assert_eq!(refused["error"], line);
    assert_eq!(choose_code, 403, "{choose_refused}");
    assert_eq!(choose_refused["error"], line);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
}

/// The ids of the units the library listing gives.
fn listed(port: u16) -> Vec<String> {
    let (code, body) = get(port, "/api/library");
    assert_eq!(code, 200, "{body}");
    body["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["id"].as_str().unwrap().to_string())
        .collect()
}

/// Spec WS2: on a first start with no config file, saving the folders
/// makes the file and the folders above it, in the form the terminal
/// version reads; the library is scanned and shown without a restart.
#[test]
fn saving_the_folders_on_a_first_start_writes_the_config_file_and_shows_the_library() {
    let dir = tempfile::tempdir().unwrap();
    common::put(&dir.path().join("home/Music"), "rain.mp3", "rain.mp3");
    let config = dir.path().join("config/garmin-music-manager/config.toml");
    let (desktop, _watch, port) = open(dir.path(), &config, None);
    wait_for(port, "/api/status", |s| s["scan"]["running"] == false);

    let (code, answer) = post(port, "/api/folders", json!({ "music": ["~/Music"] }));
    let status = wait_for(port, "/api/status", |s| {
        s["scan"]["running"] == false && s["library"]["music"][0]["reachable"] == true
    });
    let units = listed(port);
    let (_, folders) = get(port, "/api/folders");
    desktop.quit();

    assert_eq!(code, 200, "{answer}");
    assert_eq!(answer["needs_setup"], false, "{answer}");
    assert_eq!(answer["music"], json!(["~/Music"]), "{answer}");
    assert_eq!(folders["music"], json!(["~/Music"]), "{folders}");
    assert_eq!(status["config"]["found"], true, "{status}");
    assert_eq!(units, ["music:rain.mp3"]);
    let text = std::fs::read_to_string(&config).unwrap();
    assert!(text.starts_with("# "), "{text}");
    assert!(text.contains("music = [\"~/Music\"]"), "{text}");
    let terminal = garmin_music_manager::App::with_places(
        &config,
        garmin_music_manager::watch::NoWatch,
        common::places(dir.path()),
    );
    assert!(terminal.is_ok(), "the terminal version cannot read it");
}

/// Writes `text` as the config file in `dir` and gives its path.
fn config_file(dir: &Path, text: &str) -> PathBuf {
    let path = dir.join("config.toml");
    std::fs::write(&path, text).unwrap();
    path
}

/// Spec WS3: a folder that does not exist, a file given as a folder, a
/// path that is not a full path, and no folder at all are refused with the
/// path and the reason; nothing is written and the library stays.
#[test]
fn folders_that_cannot_be_used_are_refused_with_path_and_reason_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("music");
    common::put(&music, "rain.mp3", "rain.mp3");
    let text = format!(
        "# mine\n{}{}",
        common::library_config(Some(&music), None, None),
        quiet_server()
    );
    let config = config_file(dir.path(), &text);
    let (desktop, _watch, port) = open(dir.path(), &config, None);
    wait_for(port, "/api/status", |s| s["scan"]["scans_finished"] == 1);
    let missing = dir.path().join("gone");
    let file = music.join("rain.mp3");
    let file = file.to_str().unwrap();

    let cases = [
        (
            json!({ "music": [music.to_str().unwrap()], "podcasts": [missing.to_str().unwrap()] }),
            format!("{} does not exist.", missing.display()),
        ),
        (
            json!({ "audiobooks": [file] }),
            format!("{file} is not a folder."),
        ),
        (
            json!({ "music": ["Music"] }),
            "Music is not a full path: start it with / or ~/.".to_string(),
        ),
        (
            json!({ "music": [], "playlists": [] }),
            "Name at least one folder.".to_string(),
        ),
    ];
    let answers: Vec<(u16, Value)> = cases
        .iter()
        .map(|(body, _)| post(port, "/api/folders", body.clone()))
        .collect();
    let units = listed(port);
    let (_, folders) = get(port, "/api/folders");
    desktop.quit();

    for ((code, answer), (body, line)) in answers.iter().zip(&cases) {
        assert_eq!(*code, 400, "{body}: {answer}");
        assert_eq!(answer["error"], *line, "{body}");
    }
    assert_eq!(answers[0].1["refused"][0]["kind"], "podcasts");
    assert_eq!(
        answers[0].1["refused"][0]["path"],
        missing.to_str().unwrap()
    );
    assert_eq!(answers[0].1["refused"][0]["reason"], "does not exist");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
    assert_eq!(units, ["music:rain.mp3"]);
    assert_eq!(folders["music"], json!([music.to_str().unwrap()]));
}

/// Whether these tests run as root, who may read and write where the
/// permissions say no.
fn is_root() -> bool {
    std::process::Command::new("id")
        .arg("-u")
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "0")
}

/// Spec WS3: a folder that cannot be read is refused with its path and
/// the reason.
#[test]
fn a_folder_that_cannot_be_read_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    if is_root() {
        println!("NOT RUN: root may read a folder that is closed to others");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let closed = dir.path().join("closed");
    std::fs::create_dir(&closed).unwrap();
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
    let text = quiet_server();
    let config = config_file(dir.path(), &text);
    let (desktop, _watch, port) = open(dir.path(), &config, None);

    let (code, answer) = post(
        port,
        "/api/folders",
        json!({ "music": [closed.to_str().unwrap()] }),
    );
    desktop.quit();
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(code, 400, "{answer}");
    let line = answer["error"].as_str().unwrap();
    assert!(
        line.starts_with(&format!("{} cannot be read (", closed.display())),
        "{line}"
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
}

/// Spec WS4, WS2: changing the folders in a file with comments and other
/// settings changes only the folder lists; the new library is scanned and
/// served at once, with the copy record of the new music folder.
#[test]
fn a_change_of_folders_keeps_the_rest_of_the_file_and_serves_the_new_library() {
    let dir = tempfile::tempdir().unwrap();
    let old_music = dir.path().join("old");
    common::put(&old_music, "rain.mp3", "rain.mp3");
    let new_music = dir.path().join("new");
    common::put(&new_music, "Band/First Light/1.mp3", "morning.mp3");
    let server = quiet_server();
    let before = |music: &Path| {
        format!(
            "# my settings\n{server}names = [\"music.example\"] # for the phone\n\n\
             [library]\n# the share\nmusic = [{:?}]   # main\n\n\
             [convert]\nffmpeg = \"/opt/none/ffmpeg\"\n",
            music.to_str().unwrap()
        )
    };
    let config = config_file(dir.path(), &before(&old_music));
    let (desktop, _watch, port) = open(dir.path(), &config, None);
    wait_for(port, "/api/status", |s| s["scan"]["scans_finished"] == 1);
    let units_before = listed(port);

    let (code, answer) = post(
        port,
        "/api/folders",
        json!({ "music": [new_music.to_str().unwrap()] }),
    );
    let status = wait_for(port, "/api/status", |s| {
        s["scan"]["running"] == false && s["library"]["music"][0]["reachable"] == true
    });
    let units_after = listed(port);
    desktop.quit();

    assert_eq!(code, 200, "{answer}");
    assert_eq!(answer["music"], json!([new_music.to_str().unwrap()]));
    assert_eq!(units_before, ["music:rain.mp3"]);
    assert_eq!(units_after, ["music:Band/First Light"]);
    assert_eq!(
        std::fs::read_to_string(&config).unwrap(),
        before(&new_music)
    );
    assert_eq!(
        status["library"]["music"][0]["path"],
        new_music.to_str().unwrap()
    );
    assert_eq!(
        status["state_file"]["path"],
        new_music
            .join(".garmin-music-manager/state.json")
            .to_str()
            .unwrap(),
        "{status}"
    );
}

/// Spec WS7, WS4: saving the folders the file already has writes nothing
/// (no byte, no modification time) and scans the library again.
#[test]
fn saving_the_same_folders_again_leaves_the_file_untouched_and_scans_again() {
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("music");
    common::put(&music, "rain.mp3", "rain.mp3");
    let text = format!(
        "[library]\nmusic = [ {:?} ]  # spaced\n{}",
        music.to_str().unwrap(),
        quiet_server()
    );
    let config = config_file(dir.path(), &text);
    common::set_modified(&config, 1_700_000_000);
    let modified = std::fs::metadata(&config).unwrap().modified().unwrap();
    let (desktop, _watch, port) = open(dir.path(), &config, None);
    wait_for(port, "/api/status", |s| {
        s["scan"]["scans_finished"] == 1 && s["scan"]["running"] == false
    });

    let (code, answer) = post(
        port,
        "/api/folders",
        json!({ "music": [music.to_str().unwrap()], "podcasts": [] }),
    );
    let status = wait_for(port, "/api/status", |s| {
        s["scan"]["scans_finished"] == 2 && s["scan"]["running"] == false
    });
    let units = listed(port);
    desktop.quit();

    assert_eq!(code, 200, "{answer}");
    assert_eq!(status["scan"]["scans_finished"], 2);
    assert_eq!(units, ["music:rain.mp3"]);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
    assert_eq!(
        std::fs::metadata(&config).unwrap().modified().unwrap(),
        modified
    );
}

/// The desktop app over the filter library (see `common::filter_library`),
/// scanned and holding the simulated watch.
fn open_over_the_library(dir: &Path) -> (Desktop, SimulatedWatch, u16, PathBuf, String) {
    let (desktop, watch, port, config, text, _refuse) = open_over_the_library_with_switch(dir);
    (desktop, watch, port, config, text)
}

/// Like [`open_over_the_library`], with the switch that refuses the next
/// listing on the watch.
fn open_over_the_library_with_switch(
    dir: &Path,
) -> (
    Desktop,
    SimulatedWatch,
    u16,
    PathBuf,
    String,
    Arc<AtomicBool>,
) {
    let text = format!("{}{}", common::filter_library(dir), quiet_server());
    let config = config_file(dir, &text);
    let (desktop, watch, port, _opens, refuse) = open_with_switches(dir, &config, None);
    wait_for(port, "/api/status", |s| {
        s["scan"]["scans_finished"] == 1 && s["watch"]["state"] == "plugged_in"
    });
    (desktop, watch, port, config, text, refuse)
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

/// Spec WS5: while a copy runs the folders cannot be changed, and the page
/// is told so; once it ends they can.
#[test]
fn while_a_copy_runs_the_folders_cannot_be_changed() {
    let dir = tempfile::tempdir().unwrap();
    let (desktop, watch, port, config, text) = open_over_the_library(dir.path());
    let other = dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let change = json!({ "music": [other.to_str().unwrap()] });
    copy_caught_mid_file(port, &watch, &["music:rain.mp3"]);

    let (_, during) = get(port, "/api/folders");
    let (code, refused) = post(port, "/api/folders", change.clone());
    let units = listed(port);
    watch.hold_sends(false);
    wait_for(port, "/api/copy", |c| c["state"] != "running");
    let (_, after) = get(port, "/api/folders");
    let (code_after, _) = post(port, "/api/folders", change);
    desktop.quit();

    let line = "A copy is running. The folders can be changed once it ends.";
    assert_eq!(during["not_now"], line, "{during}");
    assert_eq!(code, 409, "{refused}");
    assert_eq!(refused["error"], line);
    assert!(units.contains(&"music:rain.mp3".to_string()), "{units:?}");
    assert_eq!(after["not_now"], Value::Null, "{after}");
    assert_eq!(code_after, 200);
    assert_ne!(std::fs::read_to_string(&config).unwrap(), text);
}

/// Spec WS5: while a removal runs the folders cannot be changed.
#[test]
fn while_a_removal_runs_the_folders_cannot_be_changed() {
    let dir = tempfile::tempdir().unwrap();
    let (desktop, watch, port, config, text) = open_over_the_library(dir.path());
    let ids = ["music:rain.mp3"];
    let (code, copy) = post(port, "/api/copy", json!({ "ids": ids }));
    assert_eq!(code, 202, "{copy}");
    wait_for(port, "/api/copy", |c| c["state"] != "running");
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

    let (_, during) = get(port, "/api/folders");
    let other = dir.path().join("other");
    std::fs::create_dir(&other).unwrap();
    let (code, refused) = post(
        port,
        "/api/folders",
        json!({ "music": [other.to_str().unwrap()] }),
    );
    watch.hold_deletes(false);
    wait_for(port, "/api/remove", |r| r["state"] != "running");
    desktop.quit();

    let line = "A removal is running. The folders can be changed once it ends.";
    assert_eq!(during["not_now"], line, "{during}");
    assert_eq!(code, 409, "{refused}");
    assert_eq!(refused["error"], line);
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
}

/// Spec WS6: when the config file cannot be written, the answer says so
/// with its path, and the app goes on with the folders it had.
#[test]
fn when_the_config_file_cannot_be_written_the_answer_names_it_and_the_old_library_stays() {
    use std::os::unix::fs::PermissionsExt;
    if is_root() {
        println!("NOT RUN: root may write into a read-only folder");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("music");
    common::put(&music, "rain.mp3", "rain.mp3");
    let other = dir.path().join("other");
    common::put(&other, "Band/First Light/1.mp3", "morning.mp3");
    let folder = dir.path().join("config");
    std::fs::create_dir(&folder).unwrap();
    let text = format!(
        "{}{}",
        common::library_config(Some(&music), None, None),
        quiet_server()
    );
    let config = config_file(&folder, &text);
    let (desktop, _watch, port) = open(dir.path(), &config, None);
    wait_for(port, "/api/status", |s| s["scan"]["scans_finished"] == 1);
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();

    let (code, refused) = post(
        port,
        "/api/folders",
        json!({ "music": [other.to_str().unwrap()] }),
    );
    let units = listed(port);
    let (_, folders) = get(port, "/api/folders");
    let (_, status) = get(port, "/api/status");
    desktop.quit();
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(code, 500, "{refused}");
    let line = refused["error"].as_str().unwrap();
    assert!(
        line.starts_with(&format!(
            "Cannot write the config file {}: ",
            config.display()
        )),
        "{line}"
    );
    assert!(line.ends_with(" The folders stay as they were."), "{line}");
    assert_eq!(units, ["music:rain.mp3"]);
    assert_eq!(folders["music"], json!([music.to_str().unwrap()]));
    assert_eq!(
        status["library"]["music"][0]["path"],
        music.to_str().unwrap()
    );
    assert_eq!(std::fs::read_to_string(&config).unwrap(), text);
}

/// Spec WS2 with WA6: a change of folders takes effect in place. The watch
/// session stays open: it is neither closed nor opened again.
#[test]
fn a_change_of_folders_keeps_the_watch_session_open() {
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("music");
    common::put(&music, "rain.mp3", "rain.mp3");
    let other = dir.path().join("other");
    common::put(&other, "Band/First Light/1.mp3", "morning.mp3");
    let text = format!(
        "{}{}",
        common::library_config(Some(&music), None, None),
        quiet_server()
    );
    let config = config_file(dir.path(), &text);
    let (desktop, watch, port, opens) = open_counting_opens(dir.path(), &config, None);
    wait_for(port, "/api/status", |s| {
        s["scan"]["scans_finished"] == 1 && s["watch"]["state"] == "plugged_in"
    });
    let opened_before = opens.load(Ordering::SeqCst);

    let (code, answer) = post(
        port,
        "/api/folders",
        json!({ "music": [other.to_str().unwrap()] }),
    );
    let status = wait_for(port, "/api/status", |s| {
        s["scan"]["running"] == false && s["library"]["music"][0]["reachable"] == true
    });
    std::thread::sleep(Duration::from_millis(200));
    let held = watch.is_held();
    let (_, status_after) = get(port, "/api/status");
    let opened_after = opens.load(Ordering::SeqCst);
    desktop.quit();

    assert_eq!(code, 200, "{answer}");
    assert_eq!(
        status["library"]["music"][0]["path"],
        other.to_str().unwrap()
    );
    assert!(held, "the watch was let go of");
    assert_eq!(
        status_after["watch"]["state"], "plugged_in",
        "{status_after}"
    );
    assert_eq!(opened_before, 1);
    assert_eq!(opened_after, 1, "the watch was opened again");
}

/// Spec WS1: "Choose" opens the system's folder dialog on the folder the
/// page names (from the home folder for `~/`), and answers with the folder
/// chosen.
#[test]
fn choose_opens_the_folder_dialog_and_answers_with_the_folder_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let home_music = dir.path().join("home/Music");
    std::fs::create_dir_all(&home_music).unwrap();
    let picked = dir.path().join("picked");
    let config = config_file(dir.path(), &quiet_server());
    let (choose, asked) = dialog(Some(picked.clone()));
    let (desktop, _watch, port) = open(dir.path(), &config, Some(choose));

    let (code, answer) = post(port, "/api/folders/choose", json!({ "start": "~/Music" }));
    let (code_no_start, _) = post(port, "/api/folders/choose", json!({}));
    desktop.quit();

    assert_eq!(code, 200, "{answer}");
    assert_eq!(answer["chosen"], picked.to_str().unwrap(), "{answer}");
    assert_eq!(code_no_start, 200);
    assert_eq!(
        *asked.lock().unwrap(),
        [home_music, dir.path().join("home")]
    );
}

/// Spec WS1: a dialog closed without a folder answers that nothing was
/// chosen.
#[test]
fn a_folder_dialog_closed_without_a_folder_answers_nothing_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let config = config_file(dir.path(), &quiet_server());
    let (choose, _asked) = dialog(None);
    let (desktop, _watch, port) = open(dir.path(), &config, Some(choose));

    let (code, answer) = post(port, "/api/folders/choose", json!({}));
    desktop.quit();

    assert_eq!(code, 200, "{answer}");
    assert_eq!(answer, json!({ "chosen": null }));
}

/// Spec WS1: without a folder dialog the page is told so, and the path is
/// typed instead.
#[test]
fn without_a_folder_dialog_choose_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let config = config_file(dir.path(), &quiet_server());
    let (desktop, _watch, port) = open(dir.path(), &config, None);

    let (_, folders) = get(port, "/api/folders");
    let (code, answer) = post(port, "/api/folders/choose", json!({}));
    desktop.quit();

    assert_eq!(folders["can_choose"], false, "{folders}");
    assert_eq!(code, 501, "{answer}");
    assert_eq!(
        answer["error"],
        "There is no folder dialog here. Type the path instead."
    );
}

/// Spec WS8: the terminal version refuses a change of folders whatever the
/// request holds.
#[tokio::test]
async fn the_terminal_version_refuses_a_change_of_folders_even_when_the_request_is_not_valid() {
    let dir = tempfile::tempdir().unwrap();
    let app = common::start(dir.path(), "");

    let (code, refused) =
        common::post_body(&app, "/api/folders", json!({ "music": "not a list" })).await;

    assert_eq!(code, 403, "{refused}");
}

/// Spec WS1: a config file that names no folder needs setup too; with no
/// `~/Music` nothing is suggested.
#[test]
fn a_config_file_that_names_no_folder_needs_setup() {
    let dir = tempfile::tempdir().unwrap();
    let config = config_file(
        dir.path(),
        &format!("# mine\n{}[library]\n", quiet_server()),
    );
    let (desktop, _watch, port) = open(dir.path(), &config, None);

    let (_, folders) = get(port, "/api/folders");
    desktop.quit();

    assert_eq!(folders["needs_setup"], true, "{folders}");
    assert_eq!(folders["suggested_music"], Value::Null, "{folders}");
}

/// The files below the simulated watch's music folder (in `dir/watch`)
/// with their sizes, sorted.
fn music_on_watch(dir: &Path) -> Vec<(String, u64)> {
    let top = dir.join("watch");
    let mut found = Vec::new();
    let mut folders = vec![top.join("Music")];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry.file_type().unwrap().is_dir() {
                folders.push(entry.path());
            } else {
                let rel = entry.path().strip_prefix(&top).unwrap().to_path_buf();
                let size = entry.metadata().unwrap().len();
                found.push((rel.to_string_lossy().replace('\\', "/"), size));
            }
        }
    }
    found.sort();
    found
}

/// Rain Song (rain.mp3, 1467 bytes), then the album First Light.
const RAIN_THEN_ALBUM: [&str; 3] = [
    "music:rain.mp3",
    "music:Band/First Light/1.mp3",
    "music:Band/First Light/2.mp3",
];

/// The desktop app over the filter library after a copy the cable was
/// pulled from in the middle of Morning Song (1.mp3, cut after 500
/// bytes): the copy waited for the watch and ended. The watch stays out.
fn after_a_copy_cut_by_an_unplug(dir: &Path) -> (Desktop, SimulatedWatch, u16) {
    let (desktop, watch, port, _refuse) = after_a_copy_cut_by_an_unplug_with_switch(dir);
    (desktop, watch, port)
}

/// Like [`after_a_copy_cut_by_an_unplug`], with the switch that refuses
/// the next listing on the watch.
fn after_a_copy_cut_by_an_unplug_with_switch(
    dir: &Path,
) -> (Desktop, SimulatedWatch, u16, Arc<AtomicBool>) {
    let (desktop, watch, port, _config, _text, refuse) = open_over_the_library_with_switch(dir);
    watch.unplug_after_bytes(1467 + 500);
    let (code, copy) = post(port, "/api/copy", json!({ "ids": RAIN_THEN_ALBUM }));
    assert_eq!(code, 202, "{copy}");
    let ended = wait_for(port, "/api/copy", |c| c["state"] != "running");
    assert_eq!(ended["state"], "stopped", "{ended}");
    assert_eq!(ended["reason"], "The watch was unplugged.", "{ended}");
    assert_eq!(
        music_on_watch(dir),
        [
            ("Music/Fixture Band/First Light/1.mp3".to_string(), 500),
            ("Music/Other Band/Second Wind/rain.mp3".to_string(), 1467),
        ],
        "the part of Morning Song is on the watch"
    );
    (desktop, watch, port, refuse)
}

/// Changes the music folder to `music` (podcasts and books none) and waits
/// until the new library is scanned.
fn change_the_music_folder(port: u16, music: &Path) {
    let (code, answer) = post(
        port,
        "/api/folders",
        json!({ "music": [music.to_str().unwrap()] }),
    );
    assert_eq!(code, 200, "{answer}");
    wait_for(port, "/api/status", |s| {
        s["scan"]["running"] == false && s["library"]["music"][0]["path"] == music.to_str().unwrap()
    });
}

/// Bead d0p: the part of a file an unplug left is removed when the watch
/// is back, even though the folders were changed in between so that the
/// copy record moved; the file that arrived whole is not touched.
#[test]
fn the_part_an_unplug_left_is_removed_when_the_watch_is_back_after_a_change_of_folders() {
    let dir = tempfile::tempdir().unwrap();
    let (desktop, watch, port) = after_a_copy_cut_by_an_unplug(dir.path());
    let other = dir.path().join("other");
    common::put(&other, "rain.mp3", "rain.mp3");
    change_the_music_folder(port, &other);

    watch.plug_in();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "plugged_in");
    let on_watch = music_on_watch(dir.path());
    desktop.quit();

    assert_eq!(
        on_watch,
        [("Music/Other Band/Second Wind/rain.mp3".to_string(), 1467)]
    );
}

/// Bead d0p: once the part an unplug left is removed, a copy from the new
/// folders does not send under its name again (the watch may drop a file
/// sent under a name deleted before): it gets a new file name.
#[test]
fn after_a_change_of_folders_a_copy_does_not_use_the_name_of_the_part_removed() {
    let dir = tempfile::tempdir().unwrap();
    let (desktop, watch, port) = after_a_copy_cut_by_an_unplug(dir.path());
    let other = dir.path().join("other");
    common::put(&other, "Band/First Light/1.mp3", "morning.mp3");
    change_the_music_folder(port, &other);
    watch.plug_in();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "plugged_in");

    let (code, copy) = post(
        port,
        "/api/copy",
        json!({ "ids": ["music:Band/First Light"] }),
    );
    assert_eq!(code, 202, "{copy}");
    let ended = wait_for(port, "/api/copy", |c| c["state"] != "running");
    let on_watch = music_on_watch(dir.path());
    desktop.quit();

    assert_eq!(ended["line"], "1 of 1 copied.", "{ended}");
    assert_eq!(
        on_watch,
        [
            ("Music/Fixture Band/First Light/1-2.mp3".to_string(), 1472),
            ("Music/Other Band/Second Wind/rain.mp3".to_string(), 1467),
        ]
    );
}

/// Bead d0p: a file at the noted path that is whole (exactly the size of
/// the file sent) arrived although the send was cut: after a change of
/// folders it stays on the watch when the watch is back.
#[test]
fn a_whole_file_at_the_path_of_a_cut_send_stays_after_a_change_of_folders() {
    let dir = tempfile::tempdir().unwrap();
    let (desktop, watch, port) = after_a_copy_cut_by_an_unplug(dir.path());
    // The rest of Morning Song arrived before the cable was out.
    std::fs::copy(
        common::fixture("morning.mp3"),
        dir.path()
            .join("watch/Music/Fixture Band/First Light/1.mp3"),
    )
    .unwrap();
    let other = dir.path().join("other");
    common::put(&other, "rain.mp3", "rain.mp3");
    change_the_music_folder(port, &other);

    watch.plug_in();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "plugged_in");
    let on_watch = music_on_watch(dir.path());
    desktop.quit();

    assert_eq!(
        on_watch,
        [
            ("Music/Fixture Band/First Light/1.mp3".to_string(), 1472),
            ("Music/Other Band/Second Wind/rain.mp3".to_string(), 1467),
        ]
    );
}

/// Bead d0p: the send an unplug cut is settled once. After its part was
/// removed, a file put at the same path later (smaller than the file that
/// was sent) is still there when the watch is unplugged and back again.
#[test]
fn the_send_settled_after_a_change_of_folders_is_not_settled_again_at_the_next_plug_in() {
    let dir = tempfile::tempdir().unwrap();
    let (desktop, watch, port) = after_a_copy_cut_by_an_unplug(dir.path());
    let other = dir.path().join("other");
    common::put(&other, "rain.mp3", "rain.mp3");
    change_the_music_folder(port, &other);
    watch.plug_in();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "plugged_in");
    assert_eq!(music_on_watch(dir.path()).len(), 1, "the part is removed");

    watch.unplug();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "unplugged");
    let morning = std::fs::read(common::fixture("morning.mp3")).unwrap();
    std::fs::write(
        dir.path()
            .join("watch/Music/Fixture Band/First Light/1.mp3"),
        &morning[..300],
    )
    .unwrap();
    watch.plug_in();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "plugged_in");
    let on_watch = music_on_watch(dir.path());
    desktop.quit();

    assert_eq!(
        on_watch,
        [
            ("Music/Fixture Band/First Light/1.mp3".to_string(), 300),
            ("Music/Other Band/Second Wind/rain.mp3".to_string(), 1467),
        ]
    );
}

/// Bead d0p: folders changed while no send is noted keep nothing of the
/// folders before. The cut send was settled when the watch came back
/// before the change; a file put at its path later is still there when the
/// watch is unplugged and back again after the change.
#[test]
fn folders_changed_while_no_send_is_noted_touch_nothing_on_the_watch_at_the_next_plug_in() {
    let dir = tempfile::tempdir().unwrap();
    let (desktop, watch, port) = after_a_copy_cut_by_an_unplug(dir.path());
    watch.plug_in();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "plugged_in");
    assert_eq!(music_on_watch(dir.path()).len(), 1, "the part is removed");
    let other = dir.path().join("other");
    common::put(&other, "rain.mp3", "rain.mp3");
    change_the_music_folder(port, &other);

    watch.unplug();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "unplugged");
    let morning = std::fs::read(common::fixture("morning.mp3")).unwrap();
    std::fs::write(
        dir.path()
            .join("watch/Music/Fixture Band/First Light/1.mp3"),
        &morning[..300],
    )
    .unwrap();
    watch.plug_in();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "plugged_in");
    let on_watch = music_on_watch(dir.path());
    desktop.quit();

    assert_eq!(
        on_watch,
        [
            ("Music/Fixture Band/First Light/1.mp3".to_string(), 300),
            ("Music/Other Band/Second Wind/rain.mp3".to_string(), 1467),
        ]
    );
}

/// Bead d0p: when the clean-up at taking hold of the watch fails but the
/// session stays, a copy from the new folders still never sends under the
/// path of the send the unplug cut, so the record of the folders before
/// can never meet one of its files there: every file it put on the watch
/// is still there, whole, after the next plug-in.
#[test]
fn a_copy_from_the_new_folders_is_safe_when_the_clean_up_at_open_failed() {
    let dir = tempfile::tempdir().unwrap();
    let (desktop, watch, port, refuse_a_list) =
        after_a_copy_cut_by_an_unplug_with_switch(dir.path());
    // The watch did not keep the part.
    std::fs::remove_file(
        dir.path()
            .join("watch/Music/Fixture Band/First Light/1.mp3"),
    )
    .unwrap();
    // The new folders hold the same album.
    let other = dir.path().join("other");
    common::put(&other, "Band/First Light/1.mp3", "morning.mp3");
    change_the_music_folder(port, &other);
    // The clean-up at open is refused its first listing; the session stays.
    refuse_a_list.store(true, Ordering::SeqCst);
    watch.plug_in();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "plugged_in");
    assert!(!refuse_a_list.load(Ordering::SeqCst), "nothing was listed");

    let (code, copy) = post(
        port,
        "/api/copy",
        json!({ "ids": ["music:Band/First Light"] }),
    );
    assert_eq!(code, 202, "{copy}");
    let ended = wait_for(port, "/api/copy", |c| c["state"] != "running");
    assert_eq!(ended["line"], "1 of 1 copied.", "{ended}");
    let copied = ended["items"][0]["files"][0]["watch_path"]
        .as_str()
        .unwrap()
        .to_string();
    watch.unplug();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "unplugged");
    watch.plug_in();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "plugged_in");
    let on_watch = music_on_watch(dir.path());
    desktop.quit();

    assert_ne!(copied, "Music/Fixture Band/First Light/1.mp3");
    assert_eq!(
        on_watch,
        [
            (copied, 1472),
            ("Music/Other Band/Second Wind/rain.mp3".to_string(), 1467),
        ]
    );
}

/// Bead d0p: a list whose send an unplug cut is settled only with the
/// folders it was sent from. The rule for a list ("whatever is at its path
/// is its own") holds at the cut, not later against other folders: after a
/// change of folders, the list the new folders write under the same name
/// stays on the watch, even when the clean-up at open failed and the watch
/// is unplugged and back again after their copy.
#[test]
fn the_list_of_the_new_folders_stays_when_a_list_send_was_cut_before_the_change() {
    let dir = tempfile::tempdir().unwrap();
    let playlists = dir.path().join("share/Playlists");
    common::put_text(
        &playlists,
        "Road Trip.m3u8",
        "../Music/Band/First Light/2.mp3\n../Music/rain.mp3\n",
    );
    let text = format!(
        "{}playlists = [{:?}]\n{}",
        common::filter_library(dir.path()),
        playlists.to_str().unwrap(),
        quiet_server()
    );
    let config = config_file(dir.path(), &text);
    let (desktop, watch, port, _opens, refuse_a_list) =
        open_with_switches(dir.path(), &config, None);
    wait_for(port, "/api/status", |s| {
        s["scan"]["scans_finished"] == 1 && s["watch"]["state"] == "plugged_in"
    });
    // Both tracks arrive (1472 and 1467 bytes); the list is cut after 20.
    watch.unplug_after_bytes(1472 + 1467 + 20);
    let (code, copy) = post(
        port,
        "/api/copy",
        json!({ "ids": ["playlist:Road Trip.m3u8"] }),
    );
    assert_eq!(code, 202, "{copy}");
    let ended = wait_for(port, "/api/copy", |c| c["state"] != "running");
    assert_eq!(ended["state"], "stopped", "{ended}");
    let list_on_watch = dir.path().join("watch/Music/Road Trip.m3u8");
    assert_eq!(std::fs::metadata(&list_on_watch).unwrap().len(), 20);
    // The watch did not keep the part of the list.
    std::fs::remove_file(&list_on_watch).unwrap();
    // The new folders have a playlist of the same name.
    let other = dir.path().join("other");
    common::put(&other, "Music/Band/First Light/1.mp3", "morning.mp3");
    common::put_text(
        &other.join("Playlists"),
        "Road Trip.m3u8",
        "../Music/Band/First Light/1.mp3\n",
    );
    let (code, answer) = post(
        port,
        "/api/folders",
        json!({
            "music": [other.join("Music").to_str().unwrap()],
            "playlists": [other.join("Playlists").to_str().unwrap()],
        }),
    );
    assert_eq!(code, 200, "{answer}");
    wait_for(port, "/api/status", |s| {
        s["scan"]["running"] == false
            && s["library"]["music"][0]["path"] == other.join("Music").to_str().unwrap()
    });
    refuse_a_list.store(true, Ordering::SeqCst);
    watch.plug_in();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "plugged_in");
    assert!(!refuse_a_list.load(Ordering::SeqCst), "nothing was listed");

    let (code, copy) = post(
        port,
        "/api/copy",
        json!({ "ids": ["playlist:Road Trip.m3u8"] }),
    );
    assert_eq!(code, 202, "{copy}");
    let ended = wait_for(port, "/api/copy", |c| c["state"] != "running");
    assert_eq!(ended["playlists"][0]["list"], "written", "{ended}");
    watch.unplug();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "unplugged");
    watch.plug_in();
    wait_for(port, "/api/status", |s| s["watch"]["state"] == "plugged_in");
    let list = std::fs::read_to_string(&list_on_watch);
    desktop.quit();

    assert_eq!(list.unwrap(), "0:/MUSIC/FIXTURE BAND/FIRST LIGHT/1.MP3\r\n");
}
