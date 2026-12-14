//! Tests at the HTTP API seam for the page itself: a page kept by the
//! browser is checked again, and the page's files carry the build they
//! belong to, which the status names too.

mod common;

use axum::body::{Body, to_bytes};
use axum::http::Request;
use common::{get_json, start};

/// The app over an empty library.
fn app(dir: &std::path::Path) -> garmin_music_manager::App {
    start(dir, "[library]\nmusic = []\n")
}

/// The `cache-control` header and the body of a GET.
async fn get_page(app: &garmin_music_manager::App, uri: &str) -> (Option<String>, String) {
    let response = common::send(app, Request::get(uri).body(Body::empty()).unwrap()).await;
    assert_eq!(response.status(), 200, "{uri}");
    let cache = response
        .headers()
        .get("cache-control")
        .map(|v| v.to_str().unwrap().to_string());
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (cache, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn the_page_files_are_checked_again_by_the_browser_each_time() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());

    for uri in ["/", "/style.css", "/app.js"] {
        let (cache, _) = get_page(&app, uri).await;
        assert_eq!(cache.as_deref(), Some("no-cache"), "{uri}");
    }
}

/// The build named by `?v=` after `address` in `page`.
fn stamped(page: &str, address: &str) -> String {
    let at = page
        .find(&format!("{address}?v="))
        .unwrap_or_else(|| panic!("the page does not name {address}?v=: {page}"));
    page[at + address.len() + 3..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect()
}

#[tokio::test]
async fn the_page_names_its_script_and_style_with_the_build_the_status_gives() {
    let dir = tempfile::tempdir().unwrap();
    let app = app(dir.path());

    let (_, page) = get_page(&app, "/").await;
    let (_, status) = get_json(&app, "/api/status").await;

    let build = stamped(&page, "/app.js");
    assert_eq!(build.len(), 16, "{build}");
    assert!(
        build
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)),
        "{build}"
    );
    assert_eq!(stamped(&page, "/style.css"), build);
    assert_eq!(status["build"], build.as_str());
}
