//! Tests at the browser seam: a real headless Chromium drives the page the
//! program serves, against a fixture library and a simulated watch. They
//! need Chromium or Google Chrome (see `harness::find_browser`) and fail,
//! never skip, without one.

#[path = "../common/mod.rs"]
mod common;
mod harness;

use std::time::Duration;

use harness::{Setup, Ui};

/// The text of the row in `scope` whose text contains `text`, in lower
/// case; "" when there is none.
async fn row_text(ui: &Ui, scope: &str, text: &str) -> String {
    ui.eval::<String>(&format!(
        "(() => {{ const r = [...document.querySelectorAll({} + ' .row')]
             .find(r => r.innerText.toLowerCase().includes({}));
           return r ? r.innerText.toLowerCase() : ''; }})()",
        harness::js_string(scope),
        harness::js_string(&text.to_lowercase())
    ))
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_watch_pane_shows_the_watchs_name_storage_and_its_files_by_kind() {
    let ui = Ui::open(Setup::default()).await;

    ui.wait_for_text("#watch", "Simulated watch").await;

    let watch = ui.text("#watch").await.to_lowercase();
    assert!(watch.contains("storage"), "{watch}");
    // 1472 + 3260 + 1459 bytes of audio on a watch of 32 GB.
    for line in ["audio", "other", "free"] {
        assert!(watch.contains(line), "{watch}");
    }
    assert!(watch.contains("6.2 kb"), "{watch}");
    assert!(watch.contains("32.0 gb"), "{watch}");
    assert!(watch.contains("3 of about 500 audio files"), "{watch}");
    assert!(watch.contains("music · 2"), "{watch}");
    assert!(watch.contains("podcasts · 1"), "{watch}");
    assert!(watch.contains("audiobooks · 0"), "{watch}");
    let morning = row_text(&ui, "#watch", "Morning Song").await;
    assert!(morning.contains("fixture band"), "{morning}");
    assert!(!morning.contains("not in the library"), "{morning}");
    let mixtape = row_text(&ui, "#watch", "mixtape").await;
    assert!(mixtape.contains("not in the library"), "{mixtape}");
    assert!(
        row_text(&ui, "#watch", "Episode One")
            .await
            .contains("fixture show")
    );
    ui.close().await;
}

/// The text of every row of the library list, in order, in lower case.
async fn list_rows(ui: &Ui) -> Vec<String> {
    ui.eval("[...document.querySelectorAll('#list .row')].map(r => r.innerText.toLowerCase())")
        .await
}

/// The place in the library list of the first row containing `text`.
async fn position(ui: &Ui, text: &str) -> Option<usize> {
    let text = text.to_lowercase();
    list_rows(ui).await.iter().position(|r| r.contains(&text))
}

#[tokio::test(flavor = "multi_thread")]
async fn the_library_lists_albums_loose_tracks_shows_with_their_episodes_newest_first_and_books() {
    let ui = Ui::open(Setup::default()).await;

    ui.wait_for_text("#list", "Fixture Book").await;

    let album = row_text(&ui, "#list", "First Light").await;
    assert!(album.contains("fixture band · 2 tracks"), "{album}");
    assert!(album.contains("partly"), "{album}");
    let track = row_text(&ui, "#list", "Rain Song").await;
    assert!(track.contains("other band"), "{track}");
    let show = row_text(&ui, "#list", "Fixture Show").await;
    assert!(show.contains("2 episodes"), "{show}");
    let newest = position(&ui, "Episode One").await.unwrap();
    let older = position(&ui, "chat").await.unwrap();
    let show_at = position(&ui, "Fixture Show").await.unwrap();
    assert!(
        show_at < newest && newest < older,
        "{:?}",
        list_rows(&ui).await
    );
    let episode = row_text(&ui, "#list", "Episode One").await;
    assert!(episode.contains("on the watch"), "{episode}");
    assert!(episode.contains("new"), "{episode}");
    let book = row_text(&ui, "#list", "Fixture Book").await;
    assert!(book.contains("fixture author"), "{book}");
    assert!(book.contains("new"), "{book}");
    let foreign = row_text(&ui, "#list", "mixtape").await;
    assert!(foreign.contains("not in the library"), "{foreign}");
    assert!(foreign.contains("on the watch"), "{foreign}");
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_album_opens_to_its_tracks_and_closes_again() {
    let ui = Ui::open(Setup::default()).await;
    ui.wait_for_text("#list", "First Light").await;
    assert_eq!(position(&ui, "Evening Song").await, None);

    ui.click(r#"#list [data-act="expand"][data-id="music:Band/First Light"]"#)
        .await;

    ui.wait_for_text("#list", "Evening Song").await;
    let album = position(&ui, "First Light").await.unwrap();
    assert_eq!(position(&ui, "Morning Song").await, Some(album + 1));
    assert_eq!(position(&ui, "Evening Song").await, Some(album + 2));
    assert!(
        row_text(&ui, "#list", "Morning Song")
            .await
            .contains("on the watch")
    );
    ui.click(r#"#list [data-act="expand"][data-id="music:Band/First Light"]"#)
        .await;
    ui.wait_until(
        "the album's tracks are hidden again",
        "!document.querySelector('#list').innerText.includes('Evening Song')",
        Duration::from_secs(5),
    )
    .await;
    ui.close().await;
}

/// Waits until the library list holds a row with `text`.
async fn wait_listed(ui: &Ui, text: &str) {
    ui.wait_until(
        &format!("the list shows {text:?}"),
        &format!(
            "[...document.querySelectorAll('#list .row')].some(r => r.innerText.toLowerCase().includes({}))",
            harness::js_string(&text.to_lowercase())
        ),
        Duration::from_secs(10),
    )
    .await;
}

/// Waits until the library list holds no row with `text`.
async fn wait_not_listed(ui: &Ui, text: &str) {
    ui.wait_until(
        &format!("the list no longer shows {text:?}"),
        &format!(
            "![...document.querySelectorAll('#list .row')].some(r => r.innerText.toLowerCase().includes({}))",
            harness::js_string(&text.to_lowercase())
        ),
        Duration::from_secs(10),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn typing_in_the_search_narrows_the_list_and_escape_clears_it() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "First Light").await;

    ui.click("#q").await;
    ui.type_text("RAIN so").await;

    wait_not_listed(&ui, "First Light").await;
    assert_eq!(list_rows(&ui).await.len(), 1, "{:?}", list_rows(&ui).await);
    assert!(position(&ui, "Rain Song").await.is_some());
    ui.press("Escape").await;
    wait_listed(&ui, "First Light").await;
    assert_eq!(
        ui.eval::<String>("document.querySelector('#q').value")
            .await,
        ""
    );
    assert!(position(&ui, "Fixture Book").await.is_some());
    ui.close().await;
}

/// Whether the option `name` of the filter group `group` is the current one.
async fn chosen(ui: &Ui, group: &str, name: &str) -> bool {
    ui.eval(&format!(
        "[...document.querySelectorAll('#filters [data-group=\"{group}\"] button')]
           .find(b => b.innerText.trim() === {}).getAttribute('aria-pressed') === 'true'",
        harness::js_string(name)
    ))
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_kind_filter_lists_only_that_kind() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "First Light").await;
    assert!(chosen(&ui, "kind", "All").await);

    ui.click_button("#filters", "Podcasts").await;

    wait_not_listed(&ui, "First Light").await;
    wait_listed(&ui, "Episode One").await;
    assert_eq!(position(&ui, "Fixture Book").await, None);
    assert_eq!(position(&ui, "Rain Song").await, None);
    assert!(chosen(&ui, "kind", "Podcasts").await);
    assert!(!chosen(&ui, "kind", "All").await);
    ui.click_button("#filters", "All").await;
    wait_listed(&ui, "First Light").await;
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_place_filter_lists_what_is_on_the_watch_or_what_is_not() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "Rain Song").await;

    ui.click_button("#filters", "On the watch").await;

    wait_not_listed(&ui, "Rain Song").await;
    for listed in ["First Light", "Episode One", "mixtape"] {
        assert!(position(&ui, listed).await.is_some(), "{listed}");
    }
    for hidden in ["Fixture Book", "chat"] {
        assert_eq!(position(&ui, hidden).await, None, "{hidden}");
    }
    assert!(chosen(&ui, "place", "On the watch").await);
    ui.click_button("#filters", "Not on the watch").await;
    wait_not_listed(&ui, "Episode One").await;
    for listed in ["First Light", "Rain Song", "chat", "Fixture Book"] {
        assert!(position(&ui, listed).await.is_some(), "{listed}");
    }
    assert_eq!(position(&ui, "mixtape").await, None);
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_listening_filter_lists_episodes_and_books_in_that_state_and_hides_music() {
    let ui = Ui::open(Setup::default()).await;
    ui.store
        .set(
            &["podcast:Show/chat.mp3".to_string()],
            garmin_music_manager::store::Listening::Finished,
        )
        .unwrap();
    wait_listed(&ui, "Rain Song").await;
    assert!(chosen(&ui, "listening", "Any").await);

    ui.click_button("#filters", "New").await;

    wait_not_listed(&ui, "Rain Song").await;
    assert_eq!(position(&ui, "First Light").await, None);
    assert_eq!(position(&ui, "chat").await, None);
    assert_eq!(position(&ui, "mixtape").await, None);
    for listed in ["Episode One", "Fixture Book", "Single"] {
        assert!(position(&ui, listed).await.is_some(), "{listed}");
    }
    ui.click_button("#filters", "Finished").await;
    wait_not_listed(&ui, "Episode One").await;
    assert!(position(&ui, "chat").await.is_some());
    // Music has no listening state: choosing it sets the listening filter
    // back to any, and its options are off.
    ui.click_button("#filters", "Music").await;
    wait_listed(&ui, "Rain Song").await;
    assert!(chosen(&ui, "listening", "Any").await);
    let off: bool = ui
        .eval("document.querySelector('#filters [data-group=\"listening\"] [data-value=\"new\"]').disabled")
        .await;
    assert!(off);
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_slash_key_jumps_to_the_search() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "First Light").await;
    assert_ne!(ui.eval::<String>("document.activeElement.id").await, "q");

    ui.press("/").await;

    ui.wait_until(
        "the search has the focus",
        "document.activeElement.id === 'q'",
        Duration::from_secs(5),
    )
    .await;
    assert_eq!(
        ui.eval::<String>("document.querySelector('#q').value")
            .await,
        ""
    );
    ui.type_text("rain").await;
    wait_not_listed(&ui, "First Light").await;
    ui.close().await;
}

/// Spec W3 and W5: the page follows the watch within 5 s.
const FIVE_SECONDS: Duration = Duration::from_secs(5);

#[tokio::test(flavor = "multi_thread")]
async fn unplugging_the_watch_shows_no_watch_within_5_s_and_plugging_it_in_brings_it_back() {
    let ui = Ui::open(Setup::default()).await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    wait_listed(&ui, "Episode One").await;
    let reloads = "performance.getEntriesByType('navigation').length + ':' + document.querySelectorAll('[data-reload-mark]').length";
    let _: bool = ui
        .eval("(() => { document.body.setAttribute('data-reload-mark', '1'); return true; })()")
        .await;

    ui.watch.unplug();

    ui.wait_until(
        "the watch pane says there is no watch",
        "document.querySelector('#watch').innerText.toLowerCase().includes('no watch')",
        FIVE_SECONDS,
    )
    .await;
    let pane = ui.text("#watch").await;
    assert!(pane.contains("The watch was unplugged."), "{pane}");
    assert!(pane.contains("data cable"), "{pane}");
    assert!(pane.contains("USB Mode = MTP"), "{pane}");
    assert!(!pane.contains("Simulated watch"), "{pane}");
    // The library stays, without the on-the-watch marks.
    ui.wait_until(
        "the episode is no longer marked as on the watch",
        "!document.querySelector('#list').innerText.includes('on the watch')",
        FIVE_SECONDS,
    )
    .await;
    assert!(position(&ui, "Fixture Book").await.is_some());
    ui.watch.plug_in();
    ui.wait_until(
        "the watch is back",
        "document.querySelector('#watch').innerText.includes('Simulated watch')",
        FIVE_SECONDS,
    )
    .await;
    assert_eq!(
        ui.eval::<String>(reloads).await,
        "1:1",
        "the page was reloaded"
    );
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_folder_that_is_not_reachable_shows_one_line_with_its_path_and_retry() {
    let ui = Ui::open(Setup {
        config: Some(Box::new(|dir: &std::path::Path| {
            let podcasts = dir.join("share/Podcasts");
            common::put(&podcasts, "Show/ep.mp3", "episode.mp3");
            common::library_config(Some(&dir.join("share/Music")), Some(&podcasts), None)
        })),
        ..Setup::default()
    })
    .await;
    let music = ui.dir.path().join("share/Music");

    ui.wait_for_text("#library", "not found").await;

    let line = ui.text("#libnotes").await;
    assert!(line.contains(music.to_str().unwrap()), "{line}");
    assert_eq!(
        line.lines().filter(|l| !l.trim().is_empty()).count(),
        2,
        "{line}"
    );
    assert!(line.contains("Retry"), "{line}");
    // The rest still works: the watch, and the folders that are there.
    ui.wait_for_text("#watch", "Simulated watch").await;
    wait_listed(&ui, "Episode One").await;
    common::put(&music, "rain.mp3", "rain.mp3");
    ui.click_button("#libnotes", "Retry").await;
    wait_listed(&ui, "Rain Song").await;
    ui.wait_until(
        "the line is gone",
        "document.querySelector('#libnotes').innerText.trim() === ''",
        FIVE_SECONDS,
    )
    .await;
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn picking_two_rows_shows_2_in_the_copy_tray() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "Fixture Book").await;
    ui.wait_for_text("#tray", "Nothing picked yet.").await;

    ui.click(r#"#list [data-act="pick"][data-id="music:rain.mp3"]"#)
        .await;
    ui.click(r#"#list [data-act="pick"][data-id="audiobook:Book"]"#)
        .await;

    ui.wait_for_text("#tray", "2 picked").await;
    let pressed: Vec<String> = ui
        .eval("[...document.querySelectorAll('#list [aria-pressed=\"true\"]')].map(b => b.dataset.id)")
        .await;
    assert_eq!(pressed, ["music:rain.mp3", "audiobook:Book"]);
    ui.click(r#"#list [data-act="pick"][data-id="music:rain.mp3"]"#)
        .await;
    ui.wait_for_text("#tray", "1 picked").await;
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn in_a_600_px_window_the_panes_stack_with_the_watch_first() {
    let ui = Ui::open(Setup {
        width: 600,
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    wait_listed(&ui, "First Light").await;

    let (watch, library): ((f64, f64, f64), (f64, f64, f64)) = ui
        .eval(
            "(() => { const box = id => { const r = document.getElementById(id).getBoundingClientRect();
                        return [r.left, r.top, r.width]; };
                      const w = document.getElementById('watch').getBoundingClientRect();
                      return [[w.left, w.bottom, w.width], box('library')]; })()",
        )
        .await;

    assert!(
        library.1 >= watch.1,
        "the library starts below the watch: {watch:?} {library:?}"
    );
    assert!((watch.0 - library.0).abs() < 1.0, "{watch:?} {library:?}");
    assert!((watch.2 - library.2).abs() < 1.0, "{watch:?} {library:?}");
    let page_width: f64 = ui.eval("document.documentElement.scrollWidth").await;
    assert!(
        page_width <= 600.0,
        "the page scrolls sideways: {page_width}"
    );
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_filters_and_the_rows_work_from_the_keyboard_with_a_visible_focus() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "Rain Song").await;
    ui.press("/").await;

    // From the search: All, Music, Podcasts.
    for _ in 0..3 {
        ui.press("Tab").await;
    }
    assert_eq!(
        ui.eval::<String>("document.activeElement.innerText.trim()")
            .await,
        "Podcasts"
    );
    let outline: String = ui
        .eval("getComputedStyle(document.activeElement).outlineStyle")
        .await;
    assert_ne!(outline, "none", "the focus is not visible");
    ui.press("Enter").await;
    wait_not_listed(&ui, "Rain Song").await;
    assert!(chosen(&ui, "kind", "Podcasts").await);
    let mut on_a_row = false;
    for _ in 0..30 {
        ui.press("Tab").await;
        if ui
            .eval::<String>("document.activeElement.dataset.act || ''")
            .await
            == "pick"
        {
            on_a_row = true;
            break;
        }
    }
    assert!(on_a_row, "Tab never reached a row of the list");
    ui.press(" ").await;
    ui.wait_for_text("#tray", "1 picked").await;
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_dotfile_the_library_says_where_to_create_it() {
    let ui = Ui::open(Setup {
        config: None,
        ..Setup::default()
    })
    .await;

    ui.wait_for_text("#libnotes", "No config file at").await;

    let line = ui.text("#libnotes").await;
    let dotfile = ui.dir.path().join("config.toml");
    assert!(line.contains(dotfile.to_str().unwrap()), "{line}");
    assert!(line.contains("Create that file"), "{line}");
    ui.wait_for_text("#list", "mixtape").await;
    ui.close().await;
}

/// Not a check: saves the page in its main states for the review against
/// the mockup. Run with `cargo test --test browser -- --ignored screenshots`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes the review screenshots under docs/"]
async fn screenshots_for_the_review_against_the_mockup() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs/sdlc/01-copy-to-watch/screenshots/part-one");

    let ui = Ui::open(Setup::default()).await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    wait_listed(&ui, "mixtape").await;
    ui.screenshot(&folder.join("1-watch-and-library.png")).await;
    ui.press("/").await;
    ui.type_text("song").await;
    wait_not_listed(&ui, "Fixture Book").await;
    ui.screenshot(&folder.join("3-search.png")).await;
    ui.press("Escape").await;
    wait_listed(&ui, "Fixture Book").await;
    ui.click_button("#filters", "Not on the watch").await;
    wait_not_listed(&ui, "mixtape").await;
    ui.screenshot(&folder.join("4-filter-not-on-the-watch.png"))
        .await;
    ui.close().await;

    let ui = Ui::open(Setup {
        plugged_in: false,
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "No watch found.").await;
    wait_listed(&ui, "Fixture Book").await;
    ui.screenshot(&folder.join("2-no-watch.png")).await;
    ui.close().await;

    let ui = Ui::open(Setup {
        width: 600,
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    wait_listed(&ui, "mixtape").await;
    ui.screenshot(&folder.join("5-narrow-600.png")).await;
    ui.close().await;
}
