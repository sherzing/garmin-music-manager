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
use garmin_music_manager::watch::NoWatch;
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

pub async fn request(app: &App, request: Request<Body>) -> (StatusCode, serde_json::Value) {
    let response = app.router().oneshot(request).await.unwrap();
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

pub async fn get_json(app: &App, uri: &str) -> (StatusCode, serde_json::Value) {
    request(app, Request::get(uri).body(Body::empty()).unwrap()).await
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

pub async fn wait_for_scan(app: &App) -> serde_json::Value {
    wait_for_scans(app, 1).await
}
