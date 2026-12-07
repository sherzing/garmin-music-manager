//! Helpers shared by the test files: build library trees from the fixtures.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

/// A file from `tests/fixtures/`.
pub fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

/// Copies fixture `name` to `root/rel`, making the folders on the way.
pub fn put(root: &Path, rel: &str, name: &str) -> PathBuf {
    let target = root.join(rel);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::copy(fixture(name), &target).unwrap();
    target
}

/// Writes a small non-audio file at `root/rel`.
pub fn put_text(root: &Path, rel: &str, text: &str) -> PathBuf {
    let target = root.join(rel);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, text).unwrap();
    target
}

/// Sets a file's modification time to `secs` after the Unix epoch.
pub fn set_modified(path: &Path, secs: u64) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
        .unwrap();
}

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use garmin_music_manager::watch::{Limits, NoWatch, Watch, WatchTiming};
use garmin_music_manager::{App, Places};
use tower::ServiceExt;

/// An app started from `config_text`, with home and cache folders in the
/// temp folder `dir` so tests never touch the real ones.
pub fn start(dir: &Path, config_text: &str) -> App {
    let config = dir.join("config.toml");
    std::fs::write(&config, config_text).unwrap();
    App::with_places(&config, NoWatch, places(dir)).unwrap()
}

pub fn places(dir: &Path) -> Places {
    Places {
        home: Some(dir.join("home")),
        cache_home: Some(dir.join("cache")),
    }
}

/// `[library]` with one folder per kind (`None` leaves the kind out).
pub fn library_config(
    music: Option<&Path>,
    podcasts: Option<&Path>,
    audiobooks: Option<&Path>,
) -> String {
    let mut text = String::from("[library]\n");
    for (key, folder) in [
        ("music", music),
        ("podcasts", podcasts),
        ("audiobooks", audiobooks),
    ] {
        if let Some(folder) = folder {
            text.push_str(&format!("{key} = [{:?}]\n", folder.to_str().unwrap()));
        }
    }
    text
}

/// Sends `request` to the app the way a browser on its own page would: with
/// a Host header naming the app's listen address, unless the request has
/// its own.
pub async fn send(app: &App, mut request: Request<Body>) -> axum::response::Response {
    if !request.headers().contains_key("host") {
        let host = app.listen_address().to_string();
        request.headers_mut().insert("host", host.parse().unwrap());
    }
    app.router().oneshot(request).await.unwrap()
}

pub async fn request(app: &App, request: Request<Body>) -> (StatusCode, serde_json::Value) {
    let response = send(app, request).await;
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let json = if body.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_slice(&body)
            .unwrap_or_else(|_| panic!("not JSON: {}", String::from_utf8_lossy(&body)))
    };
    (status, json)
}

/// The body of a GET, as text, whatever its type.
pub async fn get_text(app: &App, uri: &str) -> String {
    let response = send(app, Request::get(uri).body(Body::empty()).unwrap()).await;
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(body.to_vec()).unwrap()
}

pub async fn get_json(app: &App, uri: &str) -> (StatusCode, serde_json::Value) {
    request(app, Request::get(uri).body(Body::empty()).unwrap()).await
}

/// A POST with a JSON body, the way the UI sends changing requests.
pub async fn post_json(app: &App, uri: &str) -> (StatusCode, serde_json::Value) {
    let request = Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from("{}"))
        .unwrap();
    self::request(app, request).await
}

/// Waits until the app has finished `scans` scans of the library.
pub async fn wait_for_scans(app: &App, scans: u64) -> serde_json::Value {
    for _ in 0..500 {
        let (_, status) = get_json(app, "/api/status").await;
        if status["scan"]["running"] == false
            && status["scan"]["scans_finished"].as_u64().unwrap() >= scans
        {
            return status;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the scan did not finish within 10 s");
}

/// An app over the fixture library in `config_text` and the given watch,
/// looking for the watch every 20 ms and giving up on it after 200 ms
/// without progress, so watch tests run in milliseconds.
pub fn start_with_watch(dir: &Path, config_text: &str, watch: impl Watch) -> App {
    let config = dir.join("config.toml");
    std::fs::write(&config, config_text).unwrap();
    App::with_timing(&config, watch, places(dir), fast_watch_timing()).unwrap()
}

pub fn fast_watch_timing() -> WatchTiming {
    WatchTiming {
        poll: std::time::Duration::from_millis(20),
        limits: Limits {
            no_progress: watch::TEST_LIMIT,
        },
    }
}

/// Waits until the status names the watch state `state`, and gives the
/// status's `watch` part.
pub async fn wait_for_watch(app: &App, state: &str) -> serde_json::Value {
    let mut last = serde_json::Value::Null;
    for _ in 0..250 {
        let (_, status) = get_json(app, "/api/status").await;
        last = status["watch"].clone();
        if last["state"] == state {
            return last;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the watch state did not become {state} within 5 s; last: {last}");
}

pub async fn wait_for_scan(app: &App) -> serde_json::Value {
    wait_for_scans(app, 1).await
}

pub mod watch;

/// A plain HTTP/1.1 GET over a socket, so the tests need no HTTP client
/// crate. Gives the whole response, head and body.
pub async fn get_over_socket(address: std::net::SocketAddr, path: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}
