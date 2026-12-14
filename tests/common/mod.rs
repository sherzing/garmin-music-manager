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

/// The converter with ffmpeg as found on this computer. Panics when there
/// is none: the converting tests need ffmpeg and must never pass without it.
pub fn ffmpeg() -> garmin_music_manager::convert::Converter {
    let converter = garmin_music_manager::convert::Converter::find(&Default::default());
    assert!(
        converter.ffmpeg().is_some(),
        "these tests need ffmpeg: install it (apt install ffmpeg, brew install ffmpeg)"
    );
    converter
}

/// An ffmpeg that waits until the file `gate` exists, then runs the real
/// one: a shell script in `dir`, for tests that catch a copy mid-conversion.
/// Gives its path, for the dotfile's `[convert] ffmpeg`.
pub fn gated_ffmpeg(dir: &Path, gate: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let real = ffmpeg().ffmpeg().unwrap().to_path_buf();
    let script = dir.join("gated-ffmpeg");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\nwhile [ ! -e '{}' ]; do sleep 0.01; done\nexec '{}' \"$@\"\n",
            gate.display(),
            real.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

/// The audio format of a file as its bytes say (not its name): `mpeg` for
/// MP3, `mp4`, `flac`, and so on.
pub fn audio_format(path: &Path) -> String {
    let file_type = lofty::probe::Probe::open(path)
        .unwrap()
        .guess_file_type()
        .unwrap()
        .file_type()
        .unwrap_or_else(|| panic!("{} is no known audio format", path.display()));
    format!("{file_type:?}").to_lowercase()
}

/// Title, artist and album of an audio file, read back with a tag reader.
pub fn tags(path: &Path) -> (String, String, String) {
    use lofty::file::TaggedFileExt;
    use lofty::tag::Accessor;
    let file = lofty::read_from_path(path).unwrap();
    let tag = file
        .primary_tag()
        .or_else(|| file.first_tag())
        .unwrap_or_else(|| panic!("{} has no tags", path.display()));
    let text = |value: Option<std::borrow::Cow<'_, str>>| value.unwrap_or_default().into_owned();
    (text(tag.title()), text(tag.artist()), text(tag.album()))
}

/// Writes title, artist and album into the tags of the audio file at `path`.
pub fn set_tags(path: &Path, title: &str, artist: &str, album: &str) {
    use lofty::config::WriteOptions;
    use lofty::file::TaggedFileExt;
    use lofty::tag::{Accessor, Tag, TagExt};
    let file = lofty::read_from_path(path).unwrap();
    let mut tag = file
        .primary_tag()
        .cloned()
        .unwrap_or_else(|| Tag::new(file.primary_tag_type()));
    tag.set_title(title.to_string());
    tag.set_artist(artist.to_string());
    tag.set_album(album.to_string());
    tag.save_to_path(path, WriteOptions::default()).unwrap();
}

/// The bytes of the pictures (cover art) in an audio file's tags.
pub fn pictures(path: &Path) -> Vec<Vec<u8>> {
    use lofty::file::TaggedFileExt;
    let file = lofty::read_from_path(path).unwrap();
    file.tags()
        .iter()
        .flat_map(|t| t.pictures())
        .map(|p| p.data().to_vec())
        .collect()
}

/// The genre tag of an audio file, if it has one.
pub fn genre(path: &Path) -> Option<String> {
    use lofty::file::TaggedFileExt;
    use lofty::tag::Accessor;
    let file = lofty::read_from_path(path).unwrap();
    file.primary_tag()
        .or_else(|| file.first_tag())
        .and_then(|t| t.genre().map(|g| g.into_owned()))
}

/// Writes a small non-audio file at `root/rel`.
pub fn put_text(root: &Path, rel: &str, text: &str) -> PathBuf {
    let target = root.join(rel);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, text).unwrap();
    target
}

/// Writes `bytes` at `root/rel`, making the folders on the way.
pub fn put_bytes(root: &Path, rel: &str, bytes: &[u8]) -> PathBuf {
    let target = root.join(rel);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, bytes).unwrap();
    target
}

/// `n` bytes that look random, the same for the same `seed` (xorshift), so
/// a test that uses them gives the same result on every run.
pub fn noise(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(6_364_136_223_846_793_005) | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect()
}

/// A real MP3 with a damaged tag, as found in a real library: the audio of
/// fixture `name` (its own ID3v2 tag left out) behind a new ID3v2.4 tag that
/// holds `title`, `artist` and `album` and then a comment frame whose text
/// encoding byte is 9, where only 0 to 3 exist. ffmpeg skips the bad frame
/// and plays the file; the tag library refuses the whole file.
pub fn mp3_with_damaged_comment(name: &str, title: &str, artist: &str, album: &str) -> Vec<u8> {
    fn syncsafe(n: usize) -> [u8; 4] {
        [21, 14, 7, 0].map(|shift| ((n >> shift) & 0x7f) as u8)
    }
    fn frame(id: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut frame = id.to_vec();
        frame.extend(syncsafe(data.len()));
        frame.extend([0, 0]);
        frame.extend(data);
        frame
    }
    let text = |value: &str| [&[3u8][..], value.as_bytes(), &[0]].concat();
    let mut frames = Vec::new();
    frames.extend(frame(b"TIT2", &text(title)));
    frames.extend(frame(b"TPE1", &text(artist)));
    frames.extend(frame(b"TALB", &text(album)));
    frames.extend(frame(b"COMM", b"\x09eng\x00a comment"));
    let source = std::fs::read(fixture(name)).unwrap();
    let audio = if source.starts_with(b"ID3") {
        let size = source[6..10]
            .iter()
            .fold(0usize, |n, b| (n << 7) | usize::from(*b));
        &source[10 + size..]
    } else {
        &source[..]
    };
    let mut bytes = b"ID3\x04\x00\x00".to_vec();
    bytes.extend(syncsafe(frames.len()));
    bytes.extend(frames);
    bytes.extend(audio);
    bytes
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
        temp_folder: dir.join("temp"),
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

/// A POST with the JSON body `body`.
pub async fn post_body(
    app: &App,
    uri: &str,
    body: serde_json::Value,
) -> (StatusCode, serde_json::Value) {
    let request = Request::post(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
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
        not_offering_grace: std::time::Duration::ZERO,
        after_wake: std::time::Duration::from_secs(30),
        // The simulated watch counts reads, not seconds: no pause between
        // the readings of a list sent.
        list_check: garmin_music_manager::watch::ListCheck {
            pause: std::time::Duration::ZERO,
            limit: std::time::Duration::from_secs(20),
            as_sent_after: 3,
        },
        // A break of a moment is ridden out; a watch not back within this
        // shows as unplugged.
        ride_out: std::time::Duration::from_millis(150),
        ride_out_step: std::time::Duration::from_millis(5),
        resume_within: std::time::Duration::from_millis(500),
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

/// The library the filter tests use, in `dir/share`: album "First Light"
/// (1.mp3, 2.mp3), loose track rain.mp3, show "Show" (ep.mp3 tagged,
/// chat.mp3 untagged), book "Book" (01.m4b) and single-file book Single.m4b.
/// Gives the dotfile text.
pub fn filter_library(dir: &Path) -> String {
    let share = dir.join("share");
    put(&share, "Music/Band/First Light/1.mp3", "morning.mp3");
    put(&share, "Music/Band/First Light/2.mp3", "evening.mp3");
    put(&share, "Music/rain.mp3", "rain.mp3");
    let ep = put(&share, "Podcasts/Show/ep.mp3", "episode.mp3");
    set_modified(&ep, 1_760_000_000);
    let chat = put(&share, "Podcasts/Show/chat.mp3", "untagged.mp3");
    set_modified(&chat, 1_750_000_000);
    put(&share, "Books/Book/01.m4b", "book.m4b");
    put(&share, "Books/Single.m4b", "untagged.m4b");
    library_config(
        Some(&share.join("Music")),
        Some(&share.join("Podcasts")),
        Some(&share.join("Books")),
    )
}

/// The ids of the units a listing gives, in order.
pub async fn listed_ids(app: &App, uri: &str) -> Vec<String> {
    let (status, body) = get_json(app, uri).await;
    assert_eq!(status, 200, "{uri}: {body}");
    body["units"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["id"].as_str().unwrap().to_string())
        .collect()
}
