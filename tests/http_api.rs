//! Tests at the HTTP API seam: the app is started from a config file plus a
//! watch implementation, and everything is checked through HTTP responses.

mod common;

use std::path::Path;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use garmin_music_manager::App;
use garmin_music_manager::watch::NoWatch;

fn write_config(dir: &Path, text: &str) -> std::path::PathBuf {
    let path = dir.join("config.toml");
    std::fs::write(&path, text).unwrap();
    path
}

/// The app with home and cache folders inside the test's temp folder.
fn app_from(config: &Path) -> App {
    App::with_places(config, NoWatch, common::places(config.parent().unwrap())).unwrap()
}

async fn get(app: &App, uri: &str) -> (StatusCode, Option<String>, String) {
    let response = common::send(app, Request::get(uri).body(Body::empty()).unwrap()).await;
    let status = response.status();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .map(|v| v.to_str().unwrap().to_string());
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        content_type,
        String::from_utf8(body.to_vec()).unwrap(),
    )
}

#[tokio::test]
async fn the_root_serves_the_ui_page_as_html() {
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), "");
    let app = app_from(&config);

    let (status, content_type, body) = get(&app, "/").await;

    assert_eq!(status, StatusCode::OK);
    assert!(content_type.unwrap().starts_with("text/html"));
    assert!(body.contains("garmin-music-manager"));
}

#[tokio::test]
async fn the_pages_stylesheet_and_script_are_served_with_their_content_types() {
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), "");
    let app = app_from(&config);

    let (_, _, page) = get(&app, "/").await;
    let (css_status, css_type, css) = get(&app, "/style.css").await;
    let (js_status, js_type, js) = get(&app, "/app.js").await;

    assert!(page.contains(r#"href="/style.css?v="#), "{page}");
    assert!(page.contains(r#"src="/app.js?v="#), "{page}");
    assert_eq!(css_status, StatusCode::OK);
    assert!(css_type.unwrap().starts_with("text/css"));
    assert!(css.contains("--accent"), "{css}");
    assert_eq!(js_status, StatusCode::OK);
    assert!(js_type.unwrap().starts_with("text/javascript"));
    assert!(js.contains("/api/status"), "{js}");
}

fn json(body: &str) -> serde_json::Value {
    serde_json::from_str(body).unwrap()
}

#[tokio::test]
async fn status_reports_version_library_folders_per_kind_with_reachable_and_no_watch() {
    let dir = tempfile::tempdir().unwrap();
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).unwrap();
    let podcasts = dir.path().join("share-not-mounted").join("Podcasts");
    let config = write_config(
        dir.path(),
        &format!(
            "[library]\nmusic = [{:?}]\npodcasts = [{:?}]\n",
            music.to_str().unwrap(),
            podcasts.to_str().unwrap()
        ),
    );
    let app = app_from(&config);
    common::wait_for_scan(&app).await;

    let (status, content_type, body) = get(&app, "/api/status").await;

    assert_eq!(status, StatusCode::OK);
    assert!(content_type.unwrap().starts_with("application/json"));
    let body = json(&body);
    assert_eq!(body["version"], "0.1.0");
    assert_eq!(
        body["library"]["music"],
        serde_json::json!([{ "path": music.to_str().unwrap(), "reachable": true }])
    );
    assert_eq!(
        body["library"]["podcasts"],
        serde_json::json!([{ "path": podcasts.to_str().unwrap(), "reachable": false }])
    );
    assert_eq!(body["library"]["audiobooks"], serde_json::json!([]));
    assert_eq!(common::wait_for_watch(&app, "none").await["state"], "none");
}

#[tokio::test]
async fn a_missing_dotfile_starts_with_an_empty_library_and_says_where_to_create_it() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("garmin-music-manager").join("config.toml");
    let app = app_from(&missing);

    let (status, _, body) = get(&app, "/api/status").await;

    assert_eq!(status, StatusCode::OK);
    let body = json(&body);
    assert_eq!(
        body["library"],
        serde_json::json!({ "music": [], "podcasts": [], "audiobooks": [], "playlists": [] })
    );
    assert_eq!(body["config"]["found"], false);
    assert_eq!(body["config"]["path"], missing.to_str().unwrap());
    let note = body["config"]["note"].as_str().unwrap();
    assert!(note.contains(missing.to_str().unwrap()), "note: {note}");
}

#[tokio::test]
async fn by_default_the_app_listens_on_127_0_0_1_port_8377_only() {
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), "[library]\nmusic = []\n");
    let app = app_from(&config);

    assert_eq!(app.listen_address().to_string(), "127.0.0.1:8377");
}

#[tokio::test]
async fn a_wildcard_listen_address_is_refused_with_a_message_that_names_a_specific_address() {
    for wildcard in ["0.0.0.0", "::"] {
        let dir = tempfile::tempdir().unwrap();
        let config = write_config(
            dir.path(),
            &format!("[server]\naddress = \"{wildcard}\"\nport = 8377\n"),
        );

        let error = match App::with_places(&config, NoWatch, common::places(dir.path())) {
            Ok(_) => panic!("{wildcard} was accepted"),
            Err(error) => error.to_string(),
        };

        assert!(error.contains(wildcard), "{wildcard}: {error}");
        assert!(error.contains("127.0.0.1"), "{wildcard}: {error}");
    }
}

/// A plain HTTP/1.1 GET over a socket, so the test needs no HTTP client crate.
async fn get_over_socket(address: std::net::SocketAddr, path: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}

#[tokio::test]
async fn the_started_server_answers_the_page_and_the_status_on_its_address() {
    let dir = tempfile::tempdir().unwrap();
    let config = write_config(dir.path(), "[server]\naddress = \"127.0.0.1\"\nport = 0\n");
    let app = app_from(&config);

    let server = app.bind().await.unwrap();
    let address = server.local_address();
    tokio::spawn(server.run());

    assert_eq!(address.ip().to_string(), "127.0.0.1");
    let page = get_over_socket(address, "/").await;
    assert!(page.starts_with("HTTP/1.1 200"), "{page}");
    assert!(
        page.contains("<title>garmin-music-manager</title>"),
        "{page}"
    );
    let status = get_over_socket(address, "/api/status").await;
    assert!(status.starts_with("HTTP/1.1 200"), "{status}");
    assert!(status.contains(r#""watch":{"#), "{status}");
}

#[tokio::test]
async fn a_library_folder_with_a_star_is_reachable_when_the_folder_above_the_star_is() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("share").join("Talk").join("Podcasts")).unwrap();
    let pattern = dir.path().join("share").join("*").join("Podcasts");
    let unmounted = dir.path().join("not-mounted").join("*").join("Podcasts");
    let config = write_config(
        dir.path(),
        &format!(
            "[library]\npodcasts = [{:?}, {:?}]\n",
            pattern.to_str().unwrap(),
            unmounted.to_str().unwrap()
        ),
    );
    let app = app_from(&config);
    common::wait_for_scan(&app).await;

    let (_, _, body) = get(&app, "/api/status").await;

    assert_eq!(
        json(&body)["library"]["podcasts"],
        serde_json::json!([
            { "path": pattern.to_str().unwrap(), "reachable": true },
            { "path": unmounted.to_str().unwrap(), "reachable": false }
        ])
    );
}
