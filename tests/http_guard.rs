//! Tests at the HTTP API seam for the guard against other web pages: the
//! app has no login, so it answers only requests meant for it (Host check)
//! and changes something only for its own page (JSON content type, and an
//! Origin that matches the Host).

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::request;
use garmin_music_manager::App;

/// An app with `server` as its `[server]` section and an empty library.
fn app_with_server(dir: &std::path::Path, server: &str) -> App {
    common::start(dir, &format!("[server]\n{server}"))
}

fn get_with_host(uri: &str, host: &str) -> Request<Body> {
    Request::get(uri)
        .header("host", host)
        .body(Body::empty())
        .unwrap()
}

#[tokio::test]
async fn a_request_for_a_foreign_host_name_is_refused_with_a_one_line_reason() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with_server(dir.path(), "address = \"127.0.0.1\"\nport = 8377\n");

    for host in [
        "evil.example",
        "evil.example:8377",
        "127.0.0.1.evil.example:8377",
    ] {
        let (status, body) = request(&app, get_with_host("/api/status", host)).await;

        assert_eq!(status, StatusCode::FORBIDDEN, "{host}");
        let reason = body["error"].as_str().unwrap();
        assert!(reason.contains(host.split(':').next().unwrap()), "{reason}");
        assert!(!reason.contains('\n'), "{reason}");
    }
}

#[tokio::test]
async fn on_loopback_the_listen_address_and_localhost_are_accepted() {
    for (server, hosts) in [
        (
            "address = \"127.0.0.1\"\nport = 8377\n",
            &["127.0.0.1:8377", "127.0.0.1", "localhost:8377", "LocalHost"][..],
        ),
        (
            "address = \"::1\"\nport = 8377\n",
            &["[::1]:8377", "[::1]", "localhost:8377"][..],
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let app = app_with_server(dir.path(), server);

        for host in hosts {
            let (status, _) = request(&app, get_with_host("/api/status", host)).await;

            assert_eq!(status, StatusCode::OK, "{host}");
        }
    }
}

#[tokio::test]
async fn off_loopback_localhost_is_refused_and_the_listen_address_accepted() {
    let dir = tempfile::tempdir().unwrap();
    // An address from the documentation range; the app is not bound here.
    let app = app_with_server(dir.path(), "address = \"192.0.2.10\"\nport = 8377\n");

    let (localhost, _) = request(&app, get_with_host("/api/status", "localhost:8377")).await;
    let (listen, _) = request(&app, get_with_host("/api/status", "192.0.2.10:8377")).await;

    assert_eq!(localhost, StatusCode::FORBIDDEN);
    assert_eq!(listen, StatusCode::OK);
}

#[tokio::test]
async fn this_computers_host_name_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with_server(dir.path(), "address = \"127.0.0.1\"\nport = 8377\n");
    let output = std::process::Command::new("hostname").output().unwrap();
    let host_name = String::from_utf8(output.stdout).unwrap().trim().to_string();
    assert!(!host_name.is_empty());

    for host in [host_name.clone(), format!("{host_name}:8377")] {
        let (status, _) = request(&app, get_with_host("/api/status", &host)).await;

        assert_eq!(status, StatusCode::OK, "{host}");
    }
}

#[tokio::test]
async fn a_name_listed_under_server_names_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with_server(
        dir.path(),
        "address = \"192.0.2.10\"\nport = 8377\nnames = [\"music-box.example.net\", \"music-box\"]\n",
    );

    for host in [
        "music-box.example.net:8377",
        "Music-Box",
        "music-box.example.net.",
    ] {
        let (status, _) = request(&app, get_with_host("/api/status", host)).await;

        assert_eq!(status, StatusCode::OK, "{host}");
    }
    let (other, _) = request(&app, get_with_host("/api/status", "other-box:8377")).await;
    assert_eq!(other, StatusCode::FORBIDDEN);
}

/// A JSON POST to `uri` with `origin` (if any), for the app on 127.0.0.1:8377.
fn post_from(uri: &str, origin: Option<&str>) -> Request<Body> {
    let mut post = Request::post(uri)
        .header("host", "127.0.0.1:8377")
        .header("content-type", "application/json");
    if let Some(origin) = origin {
        post = post.header("origin", origin);
    }
    post.body(Body::from("{}")).unwrap()
}

#[tokio::test]
async fn a_changing_request_from_another_pages_origin_is_refused_and_from_the_apps_own_page_accepted()
 {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with_server(dir.path(), "address = \"127.0.0.1\"\nport = 8377\n");

    for foreign in [
        "http://evil.example",
        "http://127.0.0.1:9999",
        "https://127.0.0.1:8377",
        "null",
    ] {
        let (status, body) = request(&app, post_from("/api/library/rescan", Some(foreign))).await;

        assert_eq!(status, StatusCode::FORBIDDEN, "{foreign}");
        assert!(
            body["error"].as_str().unwrap().contains("Refused"),
            "{body}"
        );
    }
    let (own, _) = request(
        &app,
        post_from("/api/library/rescan", Some("http://127.0.0.1:8377")),
    )
    .await;
    let (no_origin, _) = request(&app, post_from("/api/watch/retry", None)).await;
    assert_eq!(own, StatusCode::ACCEPTED);
    assert_eq!(no_origin, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn a_changing_request_without_the_json_content_type_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with_server(dir.path(), "address = \"127.0.0.1\"\nport = 8377\n");

    for content_type in [
        None,
        Some("text/plain"),
        Some("application/x-www-form-urlencoded"),
        Some("multipart/form-data; boundary=x"),
        Some("application/jsonp"),
    ] {
        let mut post = Request::post("/api/library/rescan").header("host", "127.0.0.1:8377");
        if let Some(content_type) = content_type {
            post = post.header("content-type", content_type);
        }
        let (status, body) = request(&app, post.body(Body::from("{}")).unwrap()).await;

        assert_eq!(status, StatusCode::FORBIDDEN, "{content_type:?}");
        assert!(body["error"].as_str().unwrap().contains("JSON"), "{body}");
    }
    let charset = Request::post("/api/library/rescan")
        .header("host", "127.0.0.1:8377")
        .header("content-type", "application/json; charset=utf-8")
        .body(Body::from("{}"))
        .unwrap();
    assert_eq!(request(&app, charset).await.0, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn no_cors_headers_are_sent_not_even_to_a_preflight() {
    let dir = tempfile::tempdir().unwrap();
    let app = app_with_server(dir.path(), "address = \"127.0.0.1\"\nport = 8377\n");
    let preflight = Request::options("/api/library/rescan")
        .header("host", "127.0.0.1:8377")
        .header("origin", "http://evil.example")
        .header("access-control-request-method", "POST")
        .header("access-control-request-headers", "content-type")
        .body(Body::empty())
        .unwrap();
    let read = Request::get("/api/status")
        .header("host", "127.0.0.1:8377")
        .header("origin", "http://evil.example")
        .body(Body::empty())
        .unwrap();

    for request in [preflight, read] {
        let response = common::send(&app, request).await;

        let cors: Vec<_> = response
            .headers()
            .keys()
            .filter(|name| name.as_str().starts_with("access-control-"))
            .collect();
        assert!(cors.is_empty(), "{cors:?}");
        assert_ne!(response.status(), StatusCode::NO_CONTENT);
    }
}
