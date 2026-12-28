//! Tests at the browser seam: a real headless Chromium drives the page the
//! program serves, against a fixture library and a simulated watch. They
//! need Chromium or Google Chrome (see `harness::find_browser`) and fail,
//! never skip, without one.

#[path = "../common/mod.rs"]
mod common;
mod harness;

use std::time::Duration;

use harness::{Program, Setup, Ui};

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

/// A folder the watch cannot list: the pane shows everything else and one
/// plain line naming the folder.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_the_watch_cannot_list_is_named_in_one_line_and_the_rest_is_shown() {
    let mut setup = Setup::default();
    setup
        .on_watch
        .push(("Music/Broken/rain.mp3".into(), "rain.mp3"));
    setup.prepare = Some(Box::new(|watch| watch.refuse_to_list("Music/Broken")));
    let ui = Ui::open(setup).await;

    ui.wait_for_text(
        "#watch",
        "1 folder on the watch could not be read: Music/Broken",
    )
    .await;

    let watch = ui.text("#watch").await.to_lowercase();
    assert!(watch.contains("music · 2"), "{watch}");
    assert!(watch.contains("podcasts · 1"), "{watch}");
    assert!(
        row_text(&ui, "#watch", "Morning Song")
            .await
            .contains("fixture band")
    );
    assert_eq!(row_text(&ui, "#watch", "rain").await, "");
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
/// Waits until no row is picked. After a copy the page lets go of the
/// copied picks at once, but draws the list again only once it has read the
/// watch again, a moment after the result shows.
async fn wait_until_no_pick_is_left(ui: &Ui) {
    ui.wait_until(
        "no row is picked any more",
        "document.querySelectorAll('#list [aria-pressed=\"true\"]').length === 0",
        FIVE_SECONDS,
    )
    .await;
}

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

/// Picks `ids` by clicking their rows, waiting until each is listed.
async fn pick(ui: &Ui, ids: &[&str]) {
    for id in ids {
        let selector = format!(
            "#list [data-act=\"pick\"][data-id={}]",
            harness::js_string(id)
        );
        ui.wait_until(
            &format!("{id} can be picked"),
            &format!(
                "(b => b && !b.disabled)(document.querySelector({}))",
                harness::js_string(&selector)
            ),
            Duration::from_secs(10),
        )
        .await;
        ui.click(&selector).await;
    }
}

/// Spec C1: the tray shows the count, the size to copy and the free space
/// left afterwards, from the plan.
#[tokio::test(flavor = "multi_thread")]
async fn picking_shows_the_count_the_size_and_the_free_space_after_the_copy_in_the_tray() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "Fixture Book").await;
    ui.wait_for_text("#watch", "Simulated watch").await;

    pick(&ui, &["music:rain.mp3", "audiobook:Book"]).await;

    // rain.mp3 is 1467 bytes, the book's file 3384: each takes 32 KiB on
    // the watch, 65,536 bytes. The watch has 32 GB with a few kB used.
    ui.wait_for_text("#tray", "2 picked · 65.5 kB").await;
    ui.wait_for_text("#tray", "32.0 GB free after the copy.")
        .await;
    let copy_off: bool = ui
        .eval("document.querySelector('#tray [data-act=\"copy\"]').disabled")
        .await;
    assert!(!copy_off, "Copy is off: {}", ui.text("#tray").await);
    ui.close().await;
}

/// Whether the tray's Copy button is off.
async fn copy_is_off(ui: &Ui) -> bool {
    ui.eval("document.querySelector('#tray [data-act=\"copy\"]').disabled")
        .await
}

/// Spec C2: picks that do not fit leave Copy off, and the tray says by how
/// much.
#[tokio::test(flavor = "multi_thread")]
async fn picks_that_do_not_fit_leave_copy_off_and_the_tray_says_by_how_much() {
    // A watch of 3000 bytes, part of it taken by its identity file.
    let ui = Ui::open(Setup {
        on_watch: vec![],
        capacity: 3000,
        ..Setup::default()
    })
    .await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Simulated watch").await;

    // 1472 + 1472 + 1467 bytes, 32 KiB each on the watch: 98,304 bytes.
    pick(&ui, &["music:Band/First Light", "music:rain.mp3"]).await;

    ui.wait_for_text("#tray", "Does not fit: ").await;
    let tray = ui.text("#tray").await;
    assert!(tray.contains("2 picked · 98.3 kB"), "{tray}");
    assert!(tray.contains("too much. 98.3 kB to copy, "), "{tray}");
    assert!(copy_is_off(&ui).await, "{tray}");
    ui.close().await;
}

/// The step the tray shows for the copied item `name`, in lower case; ""
/// when the tray lists no such item.
async fn step_of(ui: &Ui, name: &str) -> String {
    ui.eval::<String>(&format!(
        "(() => {{ const r = [...document.querySelectorAll('#tray .step')]
             .find(r => r.querySelector('.name').innerText.includes({}));
           return r ? r.querySelector('.s').innerText.toLowerCase() : ''; }})()",
        harness::js_string(name)
    ))
    .await
}

/// Waits until the tray shows `step` for the item `name`.
async fn wait_for_step(ui: &Ui, name: &str, step: &str) {
    ui.wait_until(
        &format!("the tray shows {name} as {step}"),
        &format!(
            "[...document.querySelectorAll('#tray .step')].some(r =>
               r.querySelector('.name').innerText.includes({}) &&
               r.querySelector('.s').innerText.toLowerCase().startsWith({}))",
            harness::js_string(name),
            harness::js_string(step)
        ),
        Duration::from_secs(10),
    )
    .await;
}

/// Spec C7 and C9: the copy shows each item's step and the total, then the
/// result and the line to unplug the watch; the copied items show as on the
/// watch without a reload, and the picks are cleared.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_shows_its_steps_then_the_result_and_the_items_show_as_on_the_watch() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "Fixture Book").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    pick(&ui, &["music:rain.mp3", "audiobook:Book"]).await;
    ui.wait_for_text("#tray", "free after the copy").await;
    // The first send waits until it is let go, so the page is caught mid-copy.
    ui.watch.hold_sends(true);

    ui.click_button("#tray", "Copy to the watch").await;

    wait_for_step(&ui, "Rain Song", "copying").await;
    assert_eq!(step_of(&ui, "Fixture Book").await, "waiting");
    let tray = ui.text("#tray").await;
    assert!(tray.contains("0 of 2"), "{tray}");
    assert!(tray.contains("Cancel"), "{tray}");
    // While a copy runs, picking is off.
    let picking_off: bool = ui
        .eval("document.querySelector('#list [data-act=\"pick\"][data-id=\"podcast:Show/chat.mp3\"]').disabled")
        .await;
    assert!(picking_off, "a row can be picked while the copy runs");
    ui.watch.hold_sends(false);
    ui.wait_for_text("#tray", "2 of 2 copied.").await;
    ui.wait_for_text("#tray", "Unplug the watch so it can index the new files.")
        .await;
    assert_eq!(step_of(&ui, "Rain Song").await, "done");
    assert_eq!(step_of(&ui, "Fixture Book").await, "done");
    ui.wait_until(
        "Rain Song shows as on the watch in the list",
        "[...document.querySelectorAll('#list .row')].some(r => r.innerText.includes('Rain Song') && r.innerText.includes('on the watch'))",
        FIVE_SECONDS,
    )
    .await;
    ui.wait_for_text("#watch", "Rain Song").await;
    ui.wait_for_text("#watch", "Fixture Book").await;
    wait_until_no_pick_is_left(&ui).await;
    ui.click_button("#tray", "Close").await;
    ui.wait_for_text("#tray", "Nothing picked yet.").await;
    ui.close().await;
}

/// Names and tags come from files, which anyone may have made. The page shows
/// them as text and never runs them: in the list, in an opened album, in the
/// watch pane, in the copy tray and in the copy's steps.
#[tokio::test(flavor = "multi_thread")]
async fn names_and_tags_that_look_like_html_are_shown_as_text_and_never_run() {
    // No "/" in it, so it can be a file and folder name too.
    const HOSTILE: &str = r#"<img src=x onerror="window.__ran=1">"#;
    let ui = Ui::open(Setup {
        config: Some(Box::new(|dir: &std::path::Path| {
            let music = dir.join("share/Music");
            // An album whose tags look like HTML...
            for file in ["one.mp3", "two.mp3"] {
                let track = common::put(&music, &format!("Album/{file}"), "morning.mp3");
                common::set_tags(&track, HOSTILE, HOSTILE, HOSTILE);
            }
            // ...and untagged files, shown by their folder and file names.
            common::put(&music, &format!("{HOSTILE}/{HOSTILE}.mp3"), "untagged.mp3");
            let podcasts = dir.join("share/Podcasts");
            common::put(
                &podcasts,
                &format!("{HOSTILE}/{HOSTILE}.mp3"),
                "untagged.mp3",
            );
            common::library_config(Some(&music), Some(&podcasts), None)
        })),
        // A file another tool put on the watch, with such a name.
        on_watch: vec![(format!("Music/{HOSTILE}.ogg"), "untagged.ogg")],
        ..Setup::default()
    })
    .await;
    let shown_as_text = "<img src=x";

    wait_listed(&ui, shown_as_text).await;
    ui.wait_for_text("#watch", shown_as_text).await;
    // Open every album, so its tracks are drawn too.
    let albums: i64 = ui
        .eval(
            "(() => { const b = [...document.querySelectorAll('#list [data-act=\"expand\"][aria-expanded=\"false\"]')];
               b.forEach(x => x.click()); return b.length; })()",
        )
        .await;
    assert!(albums >= 1, "no album to open");
    ui.wait_until(
        "the opened album shows its tracks",
        "document.querySelectorAll('#list .row.child').length >= 2",
        FIVE_SECONDS,
    )
    .await;
    // Pick an episode and a track, mark them, and copy them.
    let ids: Vec<String> = ui
        .eval(
            "[...document.querySelectorAll('#list .row.child [data-act=\"pick\"]:not([disabled])')].map(b => b.dataset.id)",
        )
        .await;
    assert!(ids.len() >= 2, "{ids:?}");
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    pick(&ui, &ids).await;
    ui.wait_for_text("#tray", "free after the copy").await;
    ui.click_button("#tray", "started").await;
    ui.click_button("#tray", "Copy to the watch").await;
    ui.wait_for_text("#tray", "copied.").await;
    ui.wait_for_text("#tray", shown_as_text).await;

    let ran: bool = ui.eval("window.__ran !== undefined").await;
    assert!(!ran, "a name or tag ran as script");
    let planted: i64 = ui
        .eval("document.querySelectorAll('img[src=\"x\"]').length")
        .await;
    assert_eq!(planted, 0, "a name or tag became an element");
    ui.close().await;
}

/// Spec C3 and C7: a FLAC album is planned with an estimated size, shows as
/// converting, and arrives on the watch as MP3.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_the_watch_cannot_play_shows_as_converting_and_arrives_as_mp3() {
    let ui = Ui::open(Setup {
        config: Some(Box::new(|dir: &std::path::Path| {
            // An ffmpeg that waits for the file `gate` before it converts.
            let ffmpeg = common::gated_ffmpeg(dir, &dir.join("gate"));
            common::put(&dir.join("share"), "Music/Flac Album/1.flac", "tagged.flac");
            format!(
                "{}\n[convert]\nffmpeg = {:?}\n",
                common::filter_library(dir),
                ffmpeg.to_str().unwrap()
            )
        })),
        on_watch: vec![],
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "Simulated watch").await;

    // Named from its tags: "First Light", like the MP3 album. Its row says
    // in plain words that it is converted first.
    ui.wait_until(
        "the FLAC album is listed",
        "document.querySelector('#list [data-act=\"pick\"][data-id=\"music:Flac Album\"]')",
        Duration::from_secs(10),
    )
    .await;
    let label: String = ui
        .eval(
            "document.querySelector('#list [data-act=\"pick\"][data-id=\"music:Flac Album\"]').closest('.row').querySelector('.tag').innerText",
        )
        .await;
    assert_eq!(label, "converts first");
    pick(&ui, &["music:Flac Album"]).await;

    // 30 % of the FLAC file's 12068 bytes, rounded up: 3621 bytes, which
    // take 32 KiB on the watch.
    ui.wait_for_text("#tray", "1 picked · about 32.8 kB").await;
    ui.wait_for_text("#tray", "Converted sizes are estimates.")
        .await;
    ui.click_button("#tray", "Copy to the watch").await;
    wait_for_step(&ui, "First Light", "converting").await;
    std::fs::write(ui.dir.path().join("gate"), b"").unwrap();
    ui.wait_for_text("#tray", "1 of 1 copied.").await;
    assert_eq!(step_of(&ui, "First Light").await, "done");
    let arrived = ui
        .watch
        .folder()
        .join("Music/Fixture Band/First Light/1.mp3");
    assert_eq!(common::audio_format(&arrived), "mpeg");
    ui.close().await;
}

/// Waits until the tray's button `text` is there and on.
async fn wait_button_on(ui: &Ui, text: &str) {
    ui.wait_until(
        &format!("the tray's button {text:?} is on"),
        &format!(
            "[...document.querySelectorAll('#tray button')].some(b => b.innerText.trim() === {} && !b.disabled)",
            harness::js_string(text)
        ),
        Duration::from_secs(10),
    )
    .await;
}

/// Spec C8: a copy broken by an unplug says "N of M copied", lists the
/// failed items with the reason, and Retry copies only those.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_broken_part_way_says_n_of_m_copied_and_retry_copies_the_rest() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "Fixture Book").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    pick(
        &ui,
        &["music:rain.mp3", "audiobook:Book", "podcast:Show/chat.mp3"],
    )
    .await;
    ui.wait_for_text("#tray", "free after the copy").await;
    // rain.mp3 (1467 bytes) arrives; the book's file is cut off.
    ui.watch.unplug_after_bytes(1467 + 1000);

    ui.click_button("#tray", "Copy to the watch").await;

    ui.wait_for_text("#tray", "1 of 3 copied.").await;
    let tray = ui.text("#tray").await;
    assert!(tray.contains("The watch was unplugged."), "{tray}");
    assert_eq!(step_of(&ui, "Rain Song").await, "done");
    assert_eq!(
        step_of(&ui, "Fixture Book").await,
        "failed: the watch was unplugged"
    );
    assert!(tray.contains("Retry 2 failed"), "{tray}");
    // The copy is not over for the user: the unplug hint waits for the retry.
    assert!(!tray.contains("so it can index"), "{tray}");
    ui.watch.plug_in();
    ui.wait_for_text("#watch", "Simulated watch").await;
    // Back again, the watch pane lists what the broken copy left there.
    ui.wait_for_text("#watch", "Rain Song").await;
    wait_button_on(&ui, "Retry 2 failed").await;
    ui.click_button("#tray", "Retry 2 failed").await;
    ui.wait_for_text("#tray", "2 of 2 copied.").await;
    ui.wait_for_text("#tray", "Unplug the watch so it can index the new files.")
        .await;
    assert_eq!(step_of(&ui, "Rain Song").await, "");
    assert_eq!(step_of(&ui, "Fixture Book").await, "done");
    ui.wait_until(
        "the book shows as on the watch",
        "[...document.querySelectorAll('#list .row')].some(r => r.innerText.includes('Fixture Book') && r.innerText.includes('on the watch'))",
        FIVE_SECONDS,
    )
    .await;
    ui.close().await;
}

/// Decision D-81: a copy the connection cut waits for the watch, the tray
/// says so, and once the watch is back the copy goes on by itself to its
/// result.
#[tokio::test(flavor = "multi_thread")]
async fn a_copy_the_connection_cut_waits_for_the_watch_and_goes_on_by_itself() {
    let ui = Ui::open(Setup {
        resume_within: Some(Duration::from_secs(30)),
        ..Setup::default()
    })
    .await;
    wait_listed(&ui, "Fixture Book").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    pick(
        &ui,
        &["music:rain.mp3", "audiobook:Book", "podcast:Show/chat.mp3"],
    )
    .await;
    ui.wait_for_text("#tray", "free after the copy").await;
    // rain.mp3 (1467 bytes) arrives; the book's file is cut off, and the
    // watch stays away until it is plugged in again.
    ui.watch.unplug_after_bytes(1467 + 1000);

    ui.click_button("#tray", "Copy to the watch").await;

    ui.wait_for_text(
        "#tray",
        "The connection to the watch broke. Waiting for the watch to come back.",
    )
    .await;
    ui.wait_for_text("#tray", "Cancel after this file").await;
    ui.watch.plug_in();
    ui.wait_for_text("#tray", "3 of 3 copied.").await;
    let tray = ui.text("#tray").await;
    assert!(
        tray.contains("The connection broke 1 time; the copy went on by itself."),
        "{tray}"
    );
    assert!(!tray.contains("Waiting for the watch"), "{tray}");
    assert_eq!(step_of(&ui, "Fixture Book").await, "done");
    ui.close().await;
}

/// Spec C7: Cancel stops after the file being copied; what was copied stays
/// and the tray says so.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_stops_after_the_current_file_and_the_tray_says_what_was_copied() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "Fixture Book").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    pick(
        &ui,
        &["music:rain.mp3", "audiobook:Book", "podcast:Show/chat.mp3"],
    )
    .await;
    ui.wait_for_text("#tray", "free after the copy").await;
    ui.watch.hold_sends(true);
    ui.click_button("#tray", "Copy to the watch").await;
    wait_for_step(&ui, "Rain Song", "copying").await;

    ui.click_button("#tray", "Cancel after this file").await;

    ui.wait_for_text("#tray", "Stopping after this file").await;
    ui.watch.hold_sends(false);
    ui.wait_for_text("#tray", "1 of 3 copied.").await;
    let tray = ui.text("#tray").await;
    assert!(
        tray.contains("Cancelled: what was copied stays on the watch"),
        "{tray}"
    );
    assert_eq!(step_of(&ui, "Rain Song").await, "done");
    assert_eq!(step_of(&ui, "Fixture Book").await, "not copied");
    ui.wait_for_text("#watch", "Rain Song").await;
    assert!(!ui.text("#watch").await.contains("Fixture Book"));
    ui.close().await;
}

/// A page opened while a copy runs shows the running copy, and follows it
/// to the end.
#[tokio::test(flavor = "multi_thread")]
async fn a_page_opened_while_a_copy_runs_shows_that_copy() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "Fixture Book").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    pick(&ui, &["music:rain.mp3", "audiobook:Book"]).await;
    ui.wait_for_text("#tray", "free after the copy").await;
    ui.watch.hold_sends(true);
    ui.click_button("#tray", "Copy to the watch").await;
    wait_for_step(&ui, "Rain Song", "copying").await;

    ui.reload().await;

    wait_for_step(&ui, "Rain Song", "copying").await;
    assert_eq!(step_of(&ui, "Fixture Book").await, "waiting");
    ui.wait_for_text("#tray", "Cancel after this file").await;
    ui.watch.hold_sends(false);
    ui.wait_for_text("#tray", "2 of 2 copied.").await;
    ui.close().await;
}

/// The listening state the list shows for the row `id`, "" when none.
async fn listening_shown(ui: &Ui, id: &str) -> String {
    ui.eval::<String>(&format!(
        "(b => b ? b.innerText.trim() : '')(document.querySelector({}))",
        harness::js_string(&step_button(id))
    ))
    .await
}

/// The selector of the listening button of the row `id`.
fn step_button(id: &str) -> String {
    format!(
        "#list [data-act=\"step\"][data-id={}]",
        harness::js_string(id)
    )
}

/// Waits until the list shows `state` for `id`.
async fn wait_listening(ui: &Ui, id: &str, state: &str) {
    ui.wait_until(
        &format!("the list shows {id} as {state}"),
        &format!(
            "(b => b && b.innerText.trim() === {})(document.querySelector({}))",
            harness::js_string(state),
            harness::js_string(&step_button(id))
        ),
        Duration::from_secs(10),
    )
    .await;
}

/// Spec S1: one click steps an episode or book new -> started -> finished
/// -> new; the state survives a reload; a step out of the listening filter
/// takes the item off the list.
#[tokio::test(flavor = "multi_thread")]
async fn one_click_steps_a_listening_state_and_it_survives_a_reload() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "Episode One").await;
    let episode = r#"#list [data-act="step"][data-id="podcast:Show/ep.mp3"]"#;
    assert_eq!(listening_shown(&ui, "podcast:Show/ep.mp3").await, "new");

    ui.click(episode).await;

    wait_listening(&ui, "podcast:Show/ep.mp3", "started").await;
    ui.reload().await;
    wait_listening(&ui, "podcast:Show/ep.mp3", "started").await;
    ui.click(episode).await;
    wait_listening(&ui, "podcast:Show/ep.mp3", "finished").await;
    ui.click(episode).await;
    wait_listening(&ui, "podcast:Show/ep.mp3", "new").await;
    // Music has no listening state: no button on its rows.
    assert_eq!(listening_shown(&ui, "music:rain.mp3").await, "");

    ui.click_button("#filters", "New").await;
    wait_not_listed(&ui, "Rain Song").await;
    wait_listening(&ui, "audiobook:Book", "new").await;
    ui.click(r#"#list [data-act="step"][data-id="audiobook:Book"]"#)
        .await;
    wait_not_listed(&ui, "Fixture Book").await;
    assert!(position(&ui, "Episode One").await.is_some());
    ui.close().await;
}

/// Spec S1: one action sets a listening state for everything picked that
/// can have one; music in the picks is left out without an error.
#[tokio::test(flavor = "multi_thread")]
async fn mark_finished_sets_the_state_for_everything_picked() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "Fixture Book").await;
    pick(&ui, &["music:rain.mp3"]).await;
    ui.wait_for_text("#tray", "1 picked").await;
    let marks = "document.querySelector('#tray [data-act=\"mark\"]')";
    assert!(
        !ui.eval::<bool>(&format!("!!{marks}")).await,
        "the marks show for music alone"
    );

    // Episode One is on the watch, so it cannot be picked.
    pick(&ui, &["podcast:Show/chat.mp3", "audiobook:Book"]).await;
    ui.wait_until("the marks show", marks, FIVE_SECONDS).await;
    ui.click_button("#tray", "finished").await;

    for id in ["podcast:Show/chat.mp3", "audiobook:Book"] {
        wait_listening(&ui, id, "finished").await;
    }
    assert_eq!(listening_shown(&ui, "audiobook:Single.m4b").await, "new");
    assert_eq!(listening_shown(&ui, "podcast:Show/ep.mp3").await, "new");
    assert_eq!(ui.text("#problem").await.trim(), "");
    ui.close().await;
}

/// Spec W3: no watch is one line, then the things to check, each on a line
/// of its own (on a Mac a third: the question to allow the accessory); the
/// library stays usable and Copy is off.
#[tokio::test(flavor = "multi_thread")]
async fn no_watch_shows_one_line_and_the_checks_and_copy_is_off() {
    let ui = Ui::open(Setup {
        plugged_in: false,
        ..Setup::default()
    })
    .await;

    ui.wait_for_text("#watch", "No watch found.").await;

    let pane = ui.text("#watch").await;
    let lines: Vec<&str> = pane.lines().map(str::trim).collect();
    assert!(
        lines.iter().any(|l| l.starts_with("A data cable")),
        "{pane}"
    );
    assert!(
        lines.iter().any(|l| l.starts_with("USB Mode = MTP")),
        "{pane}"
    );
    assert_eq!(
        lines
            .iter()
            .any(|l| l.starts_with("If the Mac asks to allow the accessory")),
        cfg!(target_os = "macos"),
        "{pane}"
    );
    pick(&ui, &["music:rain.mp3"]).await;
    ui.wait_for_text("#tray", "1 picked").await;
    ui.wait_for_text("#tray", "Plug in the watch to copy.")
        .await;
    assert!(copy_is_off(&ui).await);
    ui.close().await;
}

/// Spec W4: another program holds the watch: the pane says so and offers
/// Retry, which brings the watch in once it is free.
#[tokio::test(flavor = "multi_thread")]
async fn a_watch_held_by_another_program_shows_its_line_and_retry_brings_it_in() {
    let ui = Ui::open(Setup {
        prepare: Some(Box::new(|watch| watch.hold_elsewhere(true))),
        ..Setup::default()
    })
    .await;

    ui.wait_for_text("#watch", "Another program holds the watch.")
        .await;
    assert!(ui.text("#watch").await.contains("Retry"));
    ui.wait_for_text("#tray", "Plug in the watch to copy.")
        .await;

    // Retry while it is still held: the line and Retry stay, and nothing
    // fails. (Retry is clicked while held because the app also looks for
    // the watch again by itself, so once it is free the button may go
    // before a click lands.)
    ui.click_button("#watch", "Retry").await;
    ui.wait_for_text("#watch", "Another program holds the watch.")
        .await;
    assert!(ui.text("#watch").await.contains("Retry"));
    assert_eq!(ui.text("#problem").await.trim(), "");
    ui.watch.hold_elsewhere(false);

    ui.wait_until(
        "the watch is in once it is free",
        "document.querySelector('#watch').innerText.includes('Simulated watch')",
        FIVE_SECONDS,
    )
    .await;
    ui.close().await;
}

/// A Garmin watch on the cable that does not offer its music storage: the
/// pane says so in one line, names what to do on the watch, and offers a
/// wake, which works from the keyboard and brings the watch in.
#[tokio::test(flavor = "multi_thread")]
async fn a_watch_not_offering_its_storage_shows_its_line_the_checks_and_a_wake_that_brings_it_in() {
    let ui = Ui::open(Setup {
        prepare: Some(Box::new(|watch| watch.not_offering_until_woken())),
        ..Setup::default()
    })
    .await;

    ui.wait_for_text(
        "#watch",
        "A Garmin watch is plugged in but is not offering its music storage.",
    )
    .await;
    let pane = ui.text("#watch").await;
    let lines: Vec<&str> = pane.lines().map(str::trim).collect();
    for check in [
        "Unplug the watch and plug it in again.",
        "Unlock the watch and answer any question on its screen.",
        "USB Mode = MTP on the watch (Watch Settings > System > Advanced > USB Mode).",
    ] {
        assert!(lines.contains(&check), "{pane}");
    }
    assert!(!pane.contains("No watch found"), "{pane}");
    assert!(!pane.contains("Retry"), "{pane}");
    ui.wait_for_text("#tray", "Plug in the watch to copy.")
        .await;

    let focused: bool = ui
        .eval(
            "(() => { const b = [...document.querySelectorAll('#watch button')]
               .find(b => b.innerText.trim() === 'Wake the watch');
             if (!b) return false; b.focus(); return document.activeElement === b; })()",
        )
        .await;
    assert!(focused, "no Wake the watch button to focus: {pane}");
    ui.press("Enter").await;

    ui.wait_until(
        "the woken watch is in",
        "document.querySelector('#watch').innerText.includes('Simulated watch')",
        FIVE_SECONDS,
    )
    .await;
    assert_eq!(ui.text("#problem").await.trim(), "");
    ui.close().await;
}

/// A watch that has just been plugged in and does not offer its music
/// storage yet: within the grace the pane says calmly that the app waits for
/// it, with no alarm, no checks and no button, and shows the watch once it
/// offers its storage.
#[tokio::test(flavor = "multi_thread")]
async fn a_watch_not_offering_yet_is_waited_for_calmly_and_shown_once_it_offers() {
    let ui = Ui::open(Setup {
        prepare: Some(Box::new(|watch| watch.not_offering_until_woken())),
        not_offering_grace: Duration::from_secs(3600),
        ..Setup::default()
    })
    .await;

    ui.wait_for_text(
        "#watch",
        "A Garmin watch is plugged in. Waiting for it to offer its music storage; this can \
         take a minute.",
    )
    .await;
    let pane = ui.text("#watch").await;
    let label: String = ui
        .eval("document.querySelector('#watch .head p').textContent")
        .await;
    assert_eq!(label, "Waiting for the watch");
    assert!(!pane.contains("not offering its music storage."), "{pane}");
    assert!(!pane.contains("USB Mode"), "{pane}");
    let buttons: usize = ui
        .eval("document.querySelectorAll('#watch button').length")
        .await;
    assert_eq!(buttons, 0, "{pane}");
    let alarming: usize = ui
        .eval("document.querySelectorAll('#watch .warn, #watch .bad').length")
        .await;
    assert_eq!(alarming, 0, "the waiting line is in a neutral tone: {pane}");

    ui.watch.start_offering();
    ui.wait_until(
        "the watch is in once it offers its storage",
        "document.querySelector('#watch').innerText.includes('Simulated watch')",
        FIVE_SECONDS,
    )
    .await;
    assert_eq!(ui.text("#problem").await.trim(), "");
    ui.close().await;
}

/// After a wake the pane says the watch was asked to start again, in place
/// of the button, while the app waits for it.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_wake_the_pane_says_the_watch_was_asked_to_start_again_instead_of_the_button() {
    let ui = Ui::open(Setup {
        prepare: Some(Box::new(|watch| watch.not_offering_even_when_woken())),
        ..Setup::default()
    })
    .await;
    ui.wait_for_text(
        "#watch",
        "A Garmin watch is plugged in but is not offering its music storage.",
    )
    .await;

    ui.click_button("#watch", "Wake the watch").await;

    ui.wait_for_text(
        "#watch",
        "Asked the watch to start again; this can take a minute.",
    )
    .await;
    let pane = ui.text("#watch").await;
    assert!(
        pane.contains("A Garmin watch is plugged in but is not offering its music storage."),
        "{pane}"
    );
    assert!(!pane.contains("Wake the watch"), "{pane}");
    assert_eq!(ui.text("#problem").await.trim(), "");
    ui.close().await;
}

/// A wake that could not be done: the pane says so, as a warning above the
/// button, which stays for another try.
#[tokio::test(flavor = "multi_thread")]
async fn a_wake_that_fails_shows_why_as_a_warning_above_the_button() {
    let ui = Ui::open(Setup {
        prepare: Some(Box::new(|watch| {
            watch.not_offering_until_woken();
            watch.fail_wakes(true);
        })),
        ..Setup::default()
    })
    .await;
    ui.wait_for_text(
        "#watch",
        "A Garmin watch is plugged in but is not offering its music storage.",
    )
    .await;

    ui.click_button("#watch", "Wake the watch").await;

    let failed = "The watch could not be started again: the simulated watch refused the reset. \
                  Unplug it and plug it in again.";
    ui.wait_for_text("#watch", failed).await;
    let pane = ui.text("#watch").await;
    let warning_above_the_button: bool = ui
        .eval(&format!(
            "(() => {{ const w = [...document.querySelectorAll('#watch .msg.warn')]
                 .find(p => p.innerText.trim() === {failed:?});
               const b = [...document.querySelectorAll('#watch button')]
                 .find(b => b.innerText.trim() === 'Wake the watch');
               return !!w && !!b
                 && !!(w.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING); }})()"
        ))
        .await;
    assert!(warning_above_the_button, "{pane}");
    assert!(!pane.contains("Asked the watch to start again"), "{pane}");
    assert_eq!(ui.text("#problem").await.trim(), "");
    ui.close().await;
}

/// Spec P2: without ffmpeg a pick that needs converting is marked, the tray
/// says it will not be copied and why, and the rest still copies.
#[tokio::test(flavor = "multi_thread")]
async fn without_ffmpeg_a_pick_that_needs_converting_is_marked_and_the_rest_copies() {
    let ui = Ui::open(Setup {
        config: Some(Box::new(|dir: &std::path::Path| {
            common::put(&dir.join("share"), "Music/loose.flac", "untagged.flac");
            format!(
                "{}\n[convert]\nffmpeg = {:?}\n",
                common::filter_library(dir),
                dir.join("no-such-ffmpeg").to_str().unwrap()
            )
        })),
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    wait_listed(&ui, "loose").await;
    let row = row_text(&ui, "#list", "loose").await;
    assert!(row.contains("needs converting"), "{row}");

    pick(&ui, &["music:loose.flac", "music:rain.mp3"]).await;

    ui.wait_for_text("#tray", "1 file needs converting and will not be copied.")
        .await;
    let tray = ui.text("#tray").await;
    assert!(tray.contains("[convert] ffmpeg"), "{tray}");
    assert!(tray.contains("free after the copy."), "{tray}");
    assert!(!copy_is_off(&ui).await, "{tray}");
    ui.click_button("#tray", "Copy to the watch").await;
    ui.wait_for_text("#tray", "1 of 1 copied.").await;
    assert_eq!(step_of(&ui, "Rain Song").await, "done");
    let loose = step_of(&ui, "loose").await;
    assert!(loose.starts_with("needs converting"), "{loose}");
    assert!(ui.watch.folder().join("Music/Other Band").exists());
    ui.close().await;
}

/// 40 music files on the watch, each a row of its own (directly in
/// `Music/`), plus the tagged episode.
fn a_full_watch() -> Vec<(String, &'static str)> {
    let mut files: Vec<(String, &'static str)> = (1..=40)
        .map(|n| (format!("Music/{n:02}.mp3"), "untagged.mp3"))
        .collect();
    files.push(("Podcasts/Show/episode.mp3".into(), "episode.mp3"));
    files
}

/// Review of part one: a long section of the watch pane is folded with its
/// count, a short one is open, and the pane scrolls inside itself, so in
/// the narrow layout the library stays within reach.
#[tokio::test(flavor = "multi_thread")]
async fn the_watch_pane_folds_a_long_section_and_scrolls_inside_itself() {
    let ui = Ui::open(Setup {
        on_watch: a_full_watch(),
        width: 600,
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "41 of about 500 audio files")
        .await;
    wait_listed(&ui, "Fixture Book").await;

    let open = |kind: &str| {
        format!(
            "(d => d ? d.open : null)(document.querySelector('#watch details[data-kind=\"{kind}\"]'))"
        )
    };
    assert_eq!(ui.eval::<Option<bool>>(&open("music")).await, Some(false));
    assert_eq!(ui.eval::<Option<bool>>(&open("podcast")).await, Some(true));
    assert!(
        ui.text("#watch")
            .await
            .to_lowercase()
            .contains("music · 40")
    );

    ui.click("#watch details[data-kind=\"music\"] summary")
        .await;

    ui.wait_until("the music section is open", &open("music"), FIVE_SECONDS)
        .await;
    let (scroll, client, library_top, height): (f64, f64, f64, f64) = ui
        .eval(
            "(() => { const w = document.getElementById('watch');
                      const top = document.getElementById('library').getBoundingClientRect().top + scrollY;
                      return [w.scrollHeight, w.clientHeight, top, innerHeight]; })()",
        )
        .await;
    assert!(
        scroll > client,
        "the pane does not scroll: {scroll} {client}"
    );
    assert!(
        library_top < height,
        "the library starts below the first screen: {library_top}"
    );
    // A copy changes the watch, so the pane is drawn again: the section
    // opened by hand stays open.
    pick(&ui, &["music:rain.mp3"]).await;
    ui.wait_for_text("#tray", "free after the copy").await;
    ui.click_button("#tray", "Copy to the watch").await;
    ui.wait_for_text("#tray", "1 of 1 copied.").await;
    ui.wait_until(
        "the watch pane counts 41 music files",
        "document.querySelector('#watch').innerText.toLowerCase().includes('music · 41')",
        FIVE_SECONDS,
    )
    .await;
    assert_eq!(ui.eval::<Option<bool>>(&open("music")).await, Some(true));
    ui.close().await;
}

/// A call to the app that fails is one line with the error's text, never
/// silent: here the app has gone away.
#[tokio::test(flavor = "multi_thread")]
async fn when_the_app_stops_answering_the_page_says_so_in_one_line() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "Fixture Book").await;
    assert_eq!(ui.text("#problem").await.trim(), "");

    ui.stop_app();

    ui.wait_for_text("#problem", "The app does not answer")
        .await;
    let line = ui.text("#problem").await;
    assert_eq!(line.trim().lines().count(), 1, "{line}");
    ui.click(r#"#list [data-act="step"][data-id="audiobook:Book"]"#)
        .await;
    ui.wait_for_text("#problem", "That did not work").await;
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

/// Not a check: saves the page in the states of the mockup's layout A, for
/// the review against it. Run with
/// `cargo test --test browser -- --ignored --exact screenshots_of_part_two_for_the_review_against_the_mockup`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes the review screenshots under docs/"]
async fn screenshots_of_part_two_for_the_review_against_the_mockup() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs/sdlc/01-copy-to-watch/screenshots/part-two");
    let picks = ["music:rain.mp3", "audiobook:Book"];

    // ok: picks in the tray with the plan's numbers.
    let ui = Ui::open(Setup::default()).await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    wait_listed(&ui, "mixtape").await;
    pick(&ui, &picks).await;
    ui.wait_for_text("#tray", "free after the copy").await;
    ui.screenshot(&folder.join("ok.png")).await;
    // copying: caught mid-file.
    ui.watch.hold_sends(true);
    ui.click_button("#tray", "Copy to the watch").await;
    wait_for_step(&ui, "Rain Song", "copying").await;
    ui.screenshot(&folder.join("copying.png")).await;
    // done.
    ui.watch.hold_sends(false);
    ui.wait_for_text("#tray", "2 of 2 copied.").await;
    ui.wait_for_text("#watch", "Rain Song").await;
    ui.screenshot(&folder.join("done.png")).await;
    ui.close().await;

    // no-watch.
    let ui = Ui::open(Setup {
        plugged_in: false,
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "No watch found.").await;
    wait_listed(&ui, "Fixture Book").await;
    pick(&ui, &picks).await;
    ui.wait_for_text("#tray", "Plug in the watch to copy.")
        .await;
    ui.screenshot(&folder.join("no-watch.png")).await;
    ui.close().await;

    // busy: another program holds the watch.
    let ui = Ui::open(Setup {
        prepare: Some(Box::new(|watch| watch.hold_elsewhere(true))),
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "Another program holds the watch.")
        .await;
    wait_listed(&ui, "Fixture Book").await;
    ui.screenshot(&folder.join("busy.png")).await;
    ui.close().await;

    // no-library: a folder that is not reachable.
    let ui = Ui::open(Setup {
        config: Some(Box::new(|dir: &std::path::Path| {
            let podcasts = dir.join("share/Podcasts");
            common::put(&podcasts, "Show/ep.mp3", "episode.mp3");
            common::library_config(Some(&dir.join("share/Music")), Some(&podcasts), None)
        })),
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#library", "not found").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    wait_listed(&ui, "Episode One").await;
    ui.screenshot(&folder.join("no-library.png")).await;
    ui.close().await;

    // no-space: picks that do not fit.
    let ui = Ui::open(Setup {
        capacity: 9000,
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    wait_listed(&ui, "Fixture Book").await;
    pick(&ui, &picks).await;
    ui.wait_for_text("#tray", "Does not fit").await;
    ui.screenshot(&folder.join("no-space.png")).await;
    ui.close().await;

    // partial: broke part-way, the watch back, Retry on.
    let ui = Ui::open(Setup::default()).await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    wait_listed(&ui, "Fixture Book").await;
    pick(
        &ui,
        &["music:rain.mp3", "audiobook:Book", "podcast:Show/chat.mp3"],
    )
    .await;
    ui.wait_for_text("#tray", "free after the copy").await;
    ui.watch.unplug_after_bytes(1467 + 1000);
    ui.click_button("#tray", "Copy to the watch").await;
    ui.wait_for_text("#tray", "1 of 3 copied.").await;
    ui.watch.plug_in();
    wait_button_on(&ui, "Retry 2 failed").await;
    ui.screenshot(&folder.join("partial.png")).await;
    ui.close().await;

    // narrow-600: a long watch pane above the library.
    let ui = Ui::open(Setup {
        on_watch: a_full_watch(),
        width: 600,
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "41 of about 500 audio files")
        .await;
    wait_listed(&ui, "Fixture Book").await;
    ui.screenshot(&folder.join("narrow-600.png")).await;
    ui.close().await;
}

// ---------- playlists (slice 02) ----------

/// The filter library with the playlist folder `share/Playlists` holding
/// `Road Trip.m3u8` (Rain Song, a file that is not there, Evening Song, the
/// episode) and `Evening.m3u` (Evening Song). Gives the dotfile text.
fn playlist_library(dir: &std::path::Path) -> String {
    let mut config = common::filter_library(dir);
    let playlists = dir.join("share/Playlists");
    common::put_text(
        &playlists,
        "Road Trip.m3u8",
        "../Music/rain.mp3\n../Music/missing.mp3\n../Music/Band/First Light/2.mp3\n\
         ../Podcasts/Show/ep.mp3\n",
    );
    common::put_text(
        &playlists,
        "Evening.m3u",
        "../Music/Band/First Light/2.mp3\n",
    );
    config.push_str(&format!(
        "playlists = [{:?}]\n",
        playlists.to_str().unwrap()
    ));
    config
}

fn with_playlists() -> Setup {
    Setup {
        config: Some(Box::new(playlist_library)),
        ..Setup::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_playlists_chip_lists_only_playlists_each_with_its_counts() {
    let ui = Ui::open(with_playlists()).await;
    wait_listed(&ui, "First Light").await;

    ui.click_button("#filters", "Playlists").await;

    wait_not_listed(&ui, "First Light").await;
    assert!(chosen(&ui, "kind", "Playlists").await);
    assert_eq!(list_rows(&ui).await.len(), 2, "{:?}", list_rows(&ui).await);
    let road_trip = row_text(&ui, "#list", "Road Trip").await;
    assert!(
        road_trip.contains("2 tracks · 1 not found · 1 left out"),
        "{road_trip}"
    );
    let evening = row_text(&ui, "#list", "Evening").await;
    assert!(evening.contains("1 track"), "{evening}");
    assert!(!evening.contains("not found"), "{evening}");
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_playlist_opens_to_its_entries_in_order_each_with_its_state() {
    let mut setup = with_playlists();
    setup
        .on_watch
        .push(("Music/Band/First Light/evening.mp3".into(), "evening.mp3"));
    let ui = Ui::open(setup).await;
    wait_listed(&ui, "Road Trip").await;
    ui.wait_for_text("#watch", "Simulated watch").await;

    ui.click(r#"#list [data-act="expand"][data-id="playlist:Road Trip.m3u8"]"#)
        .await;

    ui.wait_for_text("#list", "missing.mp3").await;
    let at = position(&ui, "Road Trip").await.unwrap();
    let rows = list_rows(&ui).await;
    let entry = |n: usize| rows[at + n].clone();
    assert!(entry(1).contains("rain song"), "{rows:?}");
    assert!(entry(1).contains("not on the watch"), "{rows:?}");
    assert!(entry(2).contains("../music/missing.mp3"), "{rows:?}");
    assert!(entry(2).contains("not found"), "{rows:?}");
    assert!(entry(3).contains("evening song"), "{rows:?}");
    assert!(entry(3).contains("on the watch"), "{rows:?}");
    assert!(!entry(3).contains("not on the watch"), "{rows:?}");
    assert!(entry(4).contains("../podcasts/show/ep.mp3"), "{rows:?}");
    assert!(entry(4).contains("left out"), "{rows:?}");
    assert!(entry(4).contains("podcast"), "{rows:?}");
    let label: String = ui
        .eval(r#"document.querySelector('#list [data-act="expand"][data-id="playlist:Road Trip.m3u8"]').getAttribute('aria-label')"#)
        .await;
    assert_eq!(label, "Hide the entries of Road Trip");
    ui.close().await;
}

/// Whether the library row of `name` carries the mark `mark` (its text in
/// the mark column, in lower case).
async fn mark_of(ui: &Ui, name: &str) -> String {
    ui.eval::<String>(&format!(
        "(() => {{ const r = [...document.querySelectorAll('#list .row')]
             .find(r => r.querySelector('.t') && r.querySelector('.t').innerText === {});
           return r ? r.querySelector('.where').innerText.toLowerCase() : ''; }})()",
        harness::js_string(name)
    ))
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picked_playlist_shows_the_plan_copies_to_done_and_then_shows_as_on_the_watch() {
    let ui = Ui::open(with_playlists()).await;
    wait_listed(&ui, "Road Trip").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    assert_eq!(mark_of(&ui, "Road Trip").await, "");

    pick(&ui, &["playlist:Road Trip.m3u8"]).await;

    ui.wait_for_text(
        "#tray",
        "2 tracks: 2 to copy, 0 on the watch; 1 not found; 1 left out (not music). \
         The playlist will be written.",
    )
    .await;
    ui.click_button("#tray", "Copy to the watch").await;
    ui.wait_for_text("#tray", "1 of 1 copied. 1 playlist written.")
        .await;
    ui.wait_for_text(
        "#tray",
        "Road Trip: 2 of 4 tracks; 1 not found; 1 left out (not music). \
         The playlist is on the watch.",
    )
    .await;
    ui.wait_until(
        "Road Trip shows as on the watch",
        "[...document.querySelectorAll('#list .row')].some(r => r.innerText.includes('Road Trip') && r.querySelector('.where.yes'))",
        FIVE_SECONDS,
    )
    .await;
    assert_eq!(mark_of(&ui, "Road Trip").await, "on the watch");
    ui.wait_for_text("#watch", "Road Trip").await;
    let watch = ui.text("#watch").await.to_lowercase();
    assert!(watch.contains("playlists · 1"), "{watch}");
    let listed = row_text(&ui, "#watch", "Road Trip").await;
    assert!(listed.contains("2 tracks"), "{listed}");
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copied_playlist_whose_file_changed_says_changed_after_a_rescan() {
    let mut setup = with_playlists();
    // A list another tool put on the watch, with the name of Evening.
    setup.prepare = Some(Box::new(|watch| {
        common::put_bytes(
            watch.folder(),
            "Music/Evening.m3u8",
            b"0:/MUSIC/SOMEONE/ELSE.MP3\r\n",
        );
    }));
    let ui = Ui::open(setup).await;
    wait_listed(&ui, "Road Trip").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    pick(&ui, &["playlist:Road Trip.m3u8"]).await;
    ui.wait_for_text("#tray", "The playlist will be written.")
        .await;
    ui.click_button("#tray", "Copy to the watch").await;
    ui.wait_for_text("#tray", "1 of 1 copied.").await;
    ui.wait_until(
        "Road Trip shows as on the watch",
        "[...document.querySelectorAll('#list .row')].some(r => r.innerText.includes('Road Trip') && r.querySelector('.where.yes'))",
        FIVE_SECONDS,
    )
    .await;

    common::put_text(
        &ui.dir.path().join("share/Playlists"),
        "Road Trip.m3u8",
        "../Music/Band/First Light/2.mp3\n../Music/rain.mp3\n",
    );
    let _: bool = ui
        .eval("fetch('/api/library/rescan', {method: 'POST', headers: {'Content-Type': 'application/json'}, body: '{}'}).then(() => true)")
        .await;

    ui.wait_until(
        "Road Trip says changed",
        "[...document.querySelectorAll('#list .row')].some(r => r.innerText.includes('Road Trip') && r.querySelector('.where').innerText === 'changed')",
        FIVE_SECONDS,
    )
    .await;
    assert_eq!(mark_of(&ui, "Evening").await, "name taken");
    let title: String = ui
        .eval("[...document.querySelectorAll('#list .row')].find(r => r.querySelector('.t') && r.querySelector('.t').innerText === 'Evening').querySelector('.where').title")
        .await;
    assert_eq!(
        title,
        "A playlist of this name is on the watch and was not put there by this tool."
    );
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_playlist_folder_that_is_not_reachable_shows_one_line_with_its_path_and_retry() {
    let ui = Ui::open(Setup {
        config: Some(Box::new(|dir: &std::path::Path| {
            let config = common::filter_library(dir);
            let gone = dir.join("share/Playlists");
            format!("{config}playlists = [{:?}]\n", gone.to_str().unwrap())
        })),
        ..Setup::default()
    })
    .await;
    let folder = ui.dir.path().join("share/Playlists");

    ui.wait_for_text("#libnotes", "Playlist folder not found")
        .await;

    let line = ui.text("#libnotes").await;
    assert!(line.contains(folder.to_str().unwrap()), "{line}");
    assert!(line.contains("Retry"), "{line}");
    // The rest still works.
    wait_listed(&ui, "First Light").await;
    common::put_text(&folder, "Found.m3u8", "../Music/rain.mp3\n");
    ui.click_button("#libnotes", "Retry").await;
    wait_listed(&ui, "Found").await;
    ui.wait_until(
        "the line is gone",
        "document.querySelector('#libnotes').innerText.trim() === ''",
        FIVE_SECONDS,
    )
    .await;
    ui.close().await;
}

/// Not a check: saves the page with playlists for the review against the
/// accepted layout. Run with
/// `cargo test --test browser -- --ignored --exact screenshots_of_playlists_for_the_review`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes the review screenshots under docs/"]
async fn screenshots_of_playlists_for_the_review() {
    use std::os::unix::fs::PermissionsExt;
    let folder =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/sdlc/02-playlists/screenshots");
    let ui = Ui::open(Setup {
        config: Some(Box::new(|dir: &std::path::Path| {
            let config = playlist_library(dir);
            let playlists = dir.join("share/Playlists");
            common::put_text(
                &playlists,
                "Morning Run.m3u8",
                "../Music/Band/First Light/1.mp3\n../Music/rain.mp3\n../Music/gone.mp3\n\
                 ../Podcasts/Show/ep.mp3\n../Books/Book/01.m4b\n",
            );
            common::put_text(&playlists, "Mixed.m3u8", "../Music/rain.mp3\n");
            common::put_text(
                &playlists,
                "Long Haul.m3u8",
                &"../Music/rain.mp3\n".repeat(201),
            );
            let locked = common::put_text(&playlists, "Locked.m3u8", "../Music/rain.mp3\n");
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            config
        })),
        // A list another tool put on the watch, with the name of Mixed.
        prepare: Some(Box::new(|watch| {
            common::put_bytes(
                watch.folder(),
                "Music/Mixed.m3u8",
                b"0:/MUSIC/OTHER/MIXTAPE.OGG\r\n",
            );
        })),
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    wait_listed(&ui, "Road Trip").await;
    ui.click_button("#filters", "Playlists").await;
    wait_not_listed(&ui, "First Light").await;
    ui.wait_for_text("#list", "over 200 tracks").await;

    // One playlist opened to its entries: on the watch, not on the watch,
    // not found, left out.
    ui.click(r#"#list [data-act="expand"][data-id="playlist:Morning Run.m3u8"]"#)
        .await;
    ui.wait_for_text("#list", "01.m4b").await;
    ui.screenshot(&folder.join("2-a-playlist-opened.png")).await;
    ui.click(r#"#list [data-act="expand"][data-id="playlist:Morning Run.m3u8"]"#)
        .await;
    wait_not_listed(&ui, "01.m4b").await;

    // A picked playlist with the plan in the tray, and one the plan leaves out.
    pick(
        &ui,
        &[
            "playlist:Road Trip.m3u8",
            "playlist:Evening.m3u",
            "playlist:Mixed.m3u8",
        ],
    )
    .await;
    ui.wait_for_text("#tray", "The playlist will be written.")
        .await;
    ui.screenshot(&folder.join("3-picked-with-the-plan.png"))
        .await;

    // The result after the copy.
    ui.click_button("#tray", "Copy to the watch").await;
    ui.wait_for_text("#tray", "copied.").await;
    ui.wait_for_text("#tray", "The playlist is on the watch.")
        .await;
    ui.wait_until(
        "Evening shows as on the watch",
        "[...document.querySelectorAll('#list .row')].some(r => r.innerText.includes('Evening') && r.querySelector('.where.yes'))",
        FIVE_SECONDS,
    )
    .await;
    ui.screenshot(&folder.join("4-after-the-copy.png")).await;
    ui.click_button("#tray", "Close").await;

    // Road Trip changes: after a rescan it says changed. Rows in each state.
    common::put_text(
        &ui.dir.path().join("share/Playlists"),
        "Road Trip.m3u8",
        "../Music/Band/First Light/2.mp3\n../Music/rain.mp3\n",
    );
    let _: bool = ui
        .eval("fetch('/api/library/rescan', {method: 'POST', headers: {'Content-Type': 'application/json'}, body: '{}'}).then(() => true)")
        .await;
    ui.wait_until(
        "Road Trip says changed",
        "[...document.querySelectorAll('#list .row')].some(r => r.innerText.includes('Road Trip') && r.querySelector('.where').innerText === 'changed')",
        FIVE_SECONDS,
    )
    .await;
    ui.screenshot(&folder.join("1-playlists-in-each-state.png"))
        .await;
    ui.close().await;

    // The watch pane with its playlists, in a window tall enough to show
    // the whole pane.
    let ui = Ui::open(Setup {
        config: Some(Box::new(playlist_library)),
        prepare: Some(Box::new(|watch| {
            common::put_bytes(
                watch.folder(),
                "Music/Mixed.m3u8",
                b"0:/MUSIC/OTHER/MIXTAPE.OGG\r\n",
            );
        })),
        height: 1150,
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    wait_listed(&ui, "Road Trip").await;
    pick(&ui, &["playlist:Road Trip.m3u8"]).await;
    ui.wait_for_text("#tray", "The playlist will be written.")
        .await;
    ui.click_button("#tray", "Copy to the watch").await;
    ui.wait_for_text("#tray", "1 of 1 copied.").await;
    ui.wait_for_text("#watch", "Road Trip").await;
    ui.screenshot(&folder.join("5-the-watch-pane-with-its-playlists.png"))
        .await;
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picked_playlist_whose_tracks_came_with_another_is_let_go_after_the_copy() {
    let ui = Ui::open(with_playlists()).await;
    wait_listed(&ui, "Road Trip").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    // Evening's one track is in Road Trip too: the copy has no item for it.
    pick(&ui, &["playlist:Road Trip.m3u8", "playlist:Evening.m3u"]).await;
    ui.wait_for_text("#tray", "Evening: 1 track: 1 to copy")
        .await;

    ui.click_button("#tray", "Copy to the watch").await;

    ui.wait_for_text("#tray", "2 playlists written.").await;
    ui.wait_until(
        "Evening shows as on the watch",
        "[...document.querySelectorAll('#list .row')].some(r => r.innerText.includes('Evening') && r.querySelector('.where.yes'))",
        FIVE_SECONDS,
    )
    .await;
    wait_until_no_pick_is_left(&ui).await;
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_playlist_whose_list_is_not_on_the_watch_has_no_mark_however_many_tracks_are_there() {
    let ui = Ui::open(Setup {
        config: Some(Box::new(|dir: &std::path::Path| {
            let config = playlist_library(dir);
            let playlists = dir.join("share/Playlists");
            // Morning Song is on the watch; Rain Song is not.
            common::put_text(
                &playlists,
                "All There.m3u8",
                "../Music/Band/First Light/1.mp3\n",
            );
            common::put_text(
                &playlists,
                "Half There.m3u8",
                "../Music/Band/First Light/1.mp3\n../Music/rain.mp3\n",
            );
            config
        })),
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    ui.wait_until(
        "All There says 1 on the watch",
        "[...document.querySelectorAll('#list .row')].some(r => r.innerText.includes('All There') && r.innerText.includes('1 on the watch'))",
        Duration::from_secs(10),
    )
    .await;

    assert_eq!(mark_of(&ui, "All There").await, "");
    assert_eq!(mark_of(&ui, "Half There").await, "");
    ui.close().await;
}

// ---------- a page older than the app ----------

/// Counts the page's status calls in `window.__polls` from now on (until
/// the page is loaded again).
async fn count_status_polls(ui: &Ui) {
    let _: bool = ui
        .eval(
            "(() => { window.__polls = 0; const f = window.fetch;
               window.fetch = (...a) => { if (String(a[0]).includes('/api/status')) window.__polls++; return f(...a); };
               return true; })()",
        )
        .await;
}

async fn set_mark(ui: &Ui) {
    let _: bool = ui.eval("(window.__mark = true)").await;
}

const UPDATED: &str = "The app was updated.";

#[tokio::test(flavor = "multi_thread")]
async fn with_nothing_ticked_a_page_older_than_the_app_reloads_itself_once() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "First Light").await;
    set_mark(&ui).await;

    ui.pretend_the_app_was_updated();

    ui.wait_until(
        "the page reloaded itself",
        "window.__mark === undefined",
        Duration::from_secs(10),
    )
    .await;
    // Still not the app's build after one reload: the notice, never a second reload.
    ui.wait_for_text("#libnotes", UPDATED).await;
    set_mark(&ui).await;
    count_status_polls(&ui).await;
    ui.wait_until(
        "three more status polls",
        "window.__polls >= 3",
        Duration::from_secs(10),
    )
    .await;
    assert!(ui.eval::<bool>("window.__mark === true").await);
    let notice = ui.text("#libnotes").await;
    assert!(
        notice.contains("This page is still the old one. Reloading clears what is ticked."),
        "{notice}"
    );
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn with_something_ticked_a_page_older_than_the_app_says_so_and_reloads_on_reload() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "Fixture Book").await;
    pick(&ui, &["music:rain.mp3"]).await;
    ui.wait_for_text("#tray", "1 picked").await;
    set_mark(&ui).await;

    ui.pretend_the_app_was_updated();

    ui.wait_for_text("#libnotes", UPDATED).await;
    assert!(ui.eval::<bool>("window.__mark === true").await);
    let pressed: Vec<String> = ui
        .eval("[...document.querySelectorAll('#list [aria-pressed=\"true\"]')].map(b => b.dataset.id)")
        .await;
    assert_eq!(pressed, ["music:rain.mp3"]);
    // By its selector: the click reloads the page, so nothing may run on
    // the page after it.
    ui.click(r#"#libnotes [data-act="reload"]"#).await;
    ui.wait_until(
        "the page reloaded",
        "window.__mark === undefined",
        Duration::from_secs(10),
    )
    .await;
    ui.close().await;
}

// ---------- removing from the watch (slice 03) ----------

const ALBUM: &str = "music:Band/First Light";

/// The text of the tray's removal part.
async fn remove_part(ui: &Ui) -> String {
    ui.text("#tray-remove").await
}

/// Waits until the tray's button `text` is there and off.
async fn wait_button_off(ui: &Ui, text: &str) {
    ui.wait_until(
        &format!("the tray's button {text:?} is off"),
        &format!(
            "[...document.querySelectorAll('#tray button')].some(b => b.innerText.trim() === {} && b.disabled)",
            harness::js_string(text)
        ),
        Duration::from_secs(10),
    )
    .await;
}

/// Spec RV1: one tick serves copy and remove. The album is partly on the
/// watch (its first track, put there by another tool): the tray offers
/// both, each with its own numbers, and Copy copies only what is missing.
#[tokio::test(flavor = "multi_thread")]
async fn a_partly_there_album_offers_copy_and_remove_each_with_its_own_numbers() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Simulated watch").await;

    pick(&ui, &[ALBUM]).await;

    // Each file takes 32 KiB on the watch: 32,768 bytes.
    ui.wait_for_text("#tray-remove", "1 file to remove. 32.8 kB comes free.")
        .await;
    ui.wait_for_text("#tray-line", "1 picked · 32.8 kB").await;
    ui.wait_for_text("#tray-line", "free after the copy.").await;
    let removal = remove_part(&ui).await;
    assert!(removal.contains("First Light"), "{removal}");
    assert!(removal.contains("free after the removal."), "{removal}");
    assert!(
        !removal.contains("free after the copy"),
        "the removal part says the copy's numbers: {removal}"
    );
    wait_button_on(&ui, "Copy to the watch").await;
    wait_button_on(&ui, "Remove from the watch").await;

    // Copy copies the missing track only, and removes nothing.
    ui.click_button("#tray", "Copy to the watch").await;
    ui.wait_for_text("#tray", "1 of 1 copied.").await;
    assert!(
        ui.watch
            .folder()
            .join("Music/Band/First Light/morning.mp3")
            .exists(),
        "the copy removed the track that was there"
    );
    ui.close().await;
}

/// Whether the file at `path` (from the top of the watch) is on the watch.
fn on_the_watch(ui: &Ui, path: &str) -> bool {
    ui.watch.folder().join(path).exists()
}

const MORNING_ON_WATCH: &str = "Music/Band/First Light/morning.mp3";

/// Spec RP4: removing takes two presses; a change of the ticks goes back
/// to the first; a watch that changed in between gets nothing removed, the
/// tray says so, shows the plan looked at again and is back at the first
/// press.
#[tokio::test(flavor = "multi_thread")]
async fn removing_takes_two_presses_and_a_watch_that_changed_in_between_gets_nothing_removed() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    pick(&ui, &[ALBUM]).await;
    wait_button_on(&ui, "Remove from the watch").await;

    ui.click_button("#tray-remove", "Remove from the watch")
        .await;

    ui.wait_for_text(
        "#tray-remove",
        "Remove 1 file from the watch? This cannot be undone on the watch.",
    )
    .await;
    wait_button_on(&ui, "Yes, remove 1 file").await;
    assert!(on_the_watch(&ui, MORNING_ON_WATCH));
    // A change of the ticks goes back to the first press.
    pick(&ui, &["music:rain.mp3"]).await;
    wait_button_on(&ui, "Remove from the watch").await;
    assert!(!remove_part(&ui).await.contains("Yes, remove"));
    pick(&ui, &["music:rain.mp3"]).await;
    ui.click_button("#tray-remove", "Remove from the watch")
        .await;
    wait_button_on(&ui, "Yes, remove 1 file").await;
    // Behind the app's back, the watch gets the album's second track.
    common::put(
        ui.watch.folder(),
        "Music/Band/First Light/evening.mp3",
        "evening.mp3",
    );

    ui.click_button("#tray-remove", "Yes, remove 1 file").await;

    ui.wait_for_text("#tray-remove", "The watch changed. Look again.")
        .await;
    ui.wait_for_text("#tray-remove", "2 files to remove.").await;
    wait_button_on(&ui, "Remove from the watch").await;
    assert!(on_the_watch(&ui, MORNING_ON_WATCH));
    ui.click_button("#tray-remove", "Remove from the watch")
        .await;
    ui.click_button("#tray-remove", "Yes, remove 2 files").await;
    ui.wait_for_text("#tray", "2 of 2 removed.").await;
    assert!(!on_the_watch(&ui, MORNING_ON_WATCH));
    assert!(!on_the_watch(&ui, "Music/Band/First Light/evening.mp3"));
    ui.close().await;
}

/// The ids of the ticked rows of the library list.
async fn ticked_ids(ui: &Ui) -> Vec<String> {
    ui.eval("[...document.querySelectorAll('#list [data-act=\"pick\"][aria-pressed=\"true\"]')].map(b => b.dataset.id)")
        .await
}

/// Ticks `ids`, presses Remove and then Yes.
async fn remove_ticked(ui: &Ui, ids: &[&str], files: &str) {
    pick(ui, ids).await;
    wait_button_on(ui, "Remove from the watch").await;
    ui.click_button("#tray-remove", "Remove from the watch")
        .await;
    ui.click_button("#tray-remove", &format!("Yes, remove {files}"))
        .await;
}

/// Waits until the simulated watch holds a delete (10 s at most).
async fn wait_for_a_held_delete(ui: &Ui) {
    for _ in 0..200 {
        if ui.watch.holding_a_delete() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the watch was asked for no delete within 10 s");
}

/// Spec RR2 and RR3: the removal shows its steps with Cancel while it runs,
/// then the result; the ticks of what is gone are let go, the rest stays
/// ticked, and the rows and the watch pane show what is on the watch now,
/// without a reload.
#[tokio::test(flavor = "multi_thread")]
async fn a_removal_shows_its_steps_then_the_result_and_the_rows_show_as_not_on_the_watch() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Episode One").await;
    set_mark(&ui).await;
    ui.watch.hold_deletes(true);

    remove_ticked(
        &ui,
        &[ALBUM, "podcast:Show/ep.mp3", "music:rain.mp3"],
        "2 files",
    )
    .await;

    wait_for_a_held_delete(&ui).await;
    ui.wait_for_text("#tray", "0 of 2").await;
    ui.wait_for_text("#tray", "Cancel after this file").await;
    assert_eq!(step_of(&ui, "First Light").await, "waiting");
    let ticking_off: bool = ui
        .eval("document.querySelector('#list [data-act=\"pick\"][data-id=\"audiobook:Book\"]').disabled")
        .await;
    assert!(ticking_off, "a row can be ticked while the removal runs");
    // The watch pane's ticks are off too, and dimmed like the library's.
    let pane: (bool, String) = ui
        .eval(&format!(
            "(b => [b.disabled, getComputedStyle(b.querySelector('.box')).opacity])(document.querySelector({}))",
            harness::js_string(&pane_tick(MIXTAPE_ON_WATCH))
        ))
        .await;
    assert_eq!(
        pane,
        (true, "0.5".to_string()),
        "the watch pane's tick while the removal runs"
    );
    ui.watch.hold_deletes(false);
    ui.wait_for_text("#tray", "2 of 2 removed.").await;
    ui.wait_for_text("#tray", "free now.").await;
    assert_eq!(step_of(&ui, "First Light").await, "removed");
    assert_eq!(step_of(&ui, "Episode One").await, "removed");
    ui.wait_until(
        "only rain.mp3 is still ticked",
        "(ids => ids.length === 1 && ids[0] === 'music:rain.mp3')([...document.querySelectorAll('#list [data-act=\"pick\"][aria-pressed=\"true\"]')].map(b => b.dataset.id))",
        FIVE_SECONDS,
    )
    .await;
    assert_eq!(mark_of(&ui, "First Light").await, "");
    assert_eq!(mark_of(&ui, "Episode One").await, "");
    ui.wait_until(
        "the watch pane no longer lists the episode",
        "!document.querySelector('#watch').innerText.includes('Episode One')",
        FIVE_SECONDS,
    )
    .await;
    assert!(!on_the_watch(&ui, MORNING_ON_WATCH));
    assert!(
        ui.eval::<bool>("window.__mark === true").await,
        "the page reloaded"
    );
    assert_eq!(ticked_ids(&ui).await, ["music:rain.mp3"]);
    ui.close().await;
}

/// Spec RR8: Cancel stops after the file being removed; what is gone stays
/// gone, the result says how many are left, and what is left stays ticked.
#[tokio::test(flavor = "multi_thread")]
async fn cancel_stops_after_the_file_being_removed_and_what_is_left_stays_ticked() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Episode One").await;
    ui.watch.hold_deletes(true);
    remove_ticked(&ui, &[ALBUM, "podcast:Show/ep.mp3"], "2 files").await;
    wait_for_a_held_delete(&ui).await;

    ui.click_button("#tray", "Cancel after this file").await;

    ui.wait_for_text("#tray", "Stopping after this file").await;
    ui.watch.hold_deletes(false);
    ui.wait_for_text("#tray", "Cancelled. 1 of 2 removed, 1 left.")
        .await;
    assert_eq!(step_of(&ui, "First Light").await, "removed");
    assert_eq!(step_of(&ui, "Episode One").await, "left on the watch");
    ui.wait_until(
        "only the episode is still ticked",
        "(ids => ids.length === 1 && ids[0] === 'podcast:Show/ep.mp3')([...document.querySelectorAll('#list [data-act=\"pick\"][aria-pressed=\"true\"]')].map(b => b.dataset.id))",
        FIVE_SECONDS,
    )
    .await;
    assert!(!on_the_watch(&ui, MORNING_ON_WATCH));
    assert!(on_the_watch(&ui, "Podcasts/Show/episode.mp3"));
    // Closed, the tray offers to remove what is left.
    ui.click_button("#tray", "Close").await;
    ui.wait_for_text("#tray-remove", "1 file to remove.").await;
    assert!(remove_part(&ui).await.contains("Episode One"));
    ui.close().await;
}

const MIXTAPE_ON_WATCH: &str = "Music/Other/mixtape.ogg";
const GYM_ON_WATCH: &str = "Music/Gym.m3u";

/// The default setup, and on the watch a list another tool wrote, `Gym`,
/// that names the file that is not in the library.
fn with_a_list_from_elsewhere() -> Setup {
    Setup {
        prepare: Some(Box::new(
            |watch: &garmin_music_manager::watch::simulated::SimulatedWatch| {
                std::fs::write(
                    watch.folder().join(GYM_ON_WATCH),
                    format!("0:/{}\r\n", MIXTAPE_ON_WATCH.to_uppercase()),
                )
                .unwrap();
            },
        )),
        ..Setup::default()
    }
}

/// The selector of the watch pane's tick of `path`.
fn pane_tick(path: &str) -> String {
    format!(
        "#watch [data-act=\"pick-watch\"][data-id={}]",
        harness::js_string(path)
    )
}

/// The watch paths of the ticks in the watch pane, ticked or not, in order.
async fn pane_ticks(ui: &Ui, pressed: bool) -> Vec<String> {
    ui.eval(&format!(
        "[...document.querySelectorAll('#watch [data-act=\"pick-watch\"]')].filter(b => b.getAttribute('aria-pressed') === '{pressed}' || {all}).map(b => b.dataset.id)",
        all = !pressed
    ))
    .await
}

/// Spec RV4: in the watch pane every file and every playlist has a tick
/// (D-94), kept apart from the library's ticks, and
/// what they tick is in the removal part. A page older than the app counts
/// them as ticked (spec PV7 of slice 02).
#[tokio::test(flavor = "multi_thread")]
async fn in_the_watch_pane_every_file_and_every_playlist_has_a_tick() {
    let ui = Ui::open(with_a_list_from_elsewhere()).await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Gym").await;

    // Every file has a tick, by watch path, those in the library too (D-94).
    assert_eq!(
        pane_ticks(&ui, false).await,
        [
            MORNING_ON_WATCH,
            MIXTAPE_ON_WATCH,
            "Podcasts/Show/episode.mp3",
            GYM_ON_WATCH
        ]
    );
    ui.click(&pane_tick(MIXTAPE_ON_WATCH)).await;
    ui.click(&pane_tick(GYM_ON_WATCH)).await;

    ui.wait_for_text("#tray-remove", "The watch holds the only copy")
        .await;
    let removal = remove_part(&ui).await;
    assert!(removal.contains("mixtape.ogg"), "{removal}");
    assert!(removal.contains("Gym"), "{removal}");
    assert_eq!(
        pane_ticks(&ui, true).await,
        [MIXTAPE_ON_WATCH, GYM_ON_WATCH]
    );
    assert!(ticked_ids(&ui).await.is_empty());
    set_mark(&ui).await;
    ui.pretend_the_app_was_updated();
    ui.wait_for_text("#libnotes", UPDATED).await;
    assert!(ui.eval::<bool>("window.__mark === true").await);
    ui.close().await;
}

/// Whether the tick of "The watch holds the only copy" is set; `None` when
/// the tray has none.
async fn only_copy_tick(ui: &Ui) -> Option<bool> {
    let pressed = ui
        .eval::<String>(
            "(b => b ? b.getAttribute('aria-pressed') : '')(document.querySelector('#tray-remove [data-act=\"only-copies\"]'))",
        )
        .await;
    (!pressed.is_empty()).then(|| pressed == "true")
}

/// Spec RP2, RP3: what only the watch holds is listed apart with its own
/// tick, off at first; without it, it stays and the rest still goes. The
/// tick goes back to off when the watch-pane ticks change and after a
/// removal. A list from elsewhere that names a file about to go gets its
/// line.
#[tokio::test(flavor = "multi_thread")]
async fn what_only_the_watch_holds_goes_only_with_its_own_tick() {
    let ui = Ui::open(with_a_list_from_elsewhere()).await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Gym").await;
    pick(&ui, &[ALBUM]).await;
    ui.click(&pane_tick(MIXTAPE_ON_WATCH)).await;

    ui.wait_for_text("#tray-remove", "The watch holds the only copy")
        .await;
    ui.wait_for_text("#tray-remove", "1 file to remove.").await;
    assert_eq!(only_copy_tick(&ui).await, Some(false));
    let removal = remove_part(&ui).await;
    assert!(
        removal.contains("Folders left empty are removed too."),
        "{removal}"
    );
    ui.click(r#"#tray-remove [data-act="only-copies"]"#).await;
    ui.wait_for_text("#tray-remove", "2 files to remove.").await;
    ui.wait_for_text(
        "#tray-remove",
        "Gym: Names 1 of these and is left as it is.",
    )
    .await;
    assert_eq!(only_copy_tick(&ui).await, Some(true));
    // A change of the watch-pane ticks sets it back to off.
    ui.click(&pane_tick(GYM_ON_WATCH)).await;
    ui.wait_until(
        "the only-copy tick is off again",
        "document.querySelector('#tray-remove [data-act=\"only-copies\"][aria-pressed=\"false\"]')",
        FIVE_SECONDS,
    )
    .await;
    ui.click(&pane_tick(GYM_ON_WATCH)).await;
    ui.wait_for_text("#tray-remove", "1 file to remove.").await;

    ui.click_button("#tray-remove", "Remove from the watch")
        .await;
    ui.click_button("#tray-remove", "Yes, remove 1 file").await;

    ui.wait_for_text("#tray", "1 of 1 removed.").await;
    assert!(!on_the_watch(&ui, MORNING_ON_WATCH));
    assert!(on_the_watch(&ui, MIXTAPE_ON_WATCH));
    ui.click_button("#tray", "Close").await;
    ui.wait_for_text("#tray-remove", "The watch holds the only copy")
        .await;
    assert_eq!(pane_ticks(&ui, true).await, [MIXTAPE_ON_WATCH]);
    assert_eq!(only_copy_tick(&ui).await, Some(false));
    ui.click(r#"#tray-remove [data-act="only-copies"]"#).await;
    ui.wait_for_text("#tray-remove", "1 file to remove.").await;
    ui.click_button("#tray-remove", "Remove from the watch")
        .await;
    ui.click_button("#tray-remove", "Yes, remove 1 file").await;
    ui.wait_for_text("#tray", "1 of 1 removed.").await;
    assert!(!on_the_watch(&ui, MIXTAPE_ON_WATCH));
    ui.wait_until(
        "the watch pane no longer lists the file",
        "!document.querySelector('#watch').innerText.includes('mixtape')",
        FIVE_SECONDS,
    )
    .await;
    assert!(pane_ticks(&ui, true).await.is_empty());
    ui.close().await;
}

/// Spec RV3: one button ticks every episode and book that is finished and
/// on the watch, whatever the filters show, and the tray lists them by
/// name. With no watch it is off.
#[tokio::test(flavor = "multi_thread")]
async fn pick_all_finished_on_the_watch_ticks_them_whatever_the_filters_show() {
    let mut on_watch = Setup::default().on_watch;
    on_watch.push(("Audiobooks/Book/01.m4b".into(), "book.m4b"));
    let ui = Ui::open(Setup {
        on_watch,
        ..Setup::default()
    })
    .await;
    // Finished: the episode and the book on the watch, and an episode
    // that is not on the watch.
    ui.store
        .set(
            &[
                "podcast:Show/ep.mp3".to_string(),
                "podcast:Show/chat.mp3".to_string(),
                "audiobook:Book".to_string(),
            ],
            garmin_music_manager::store::Listening::Finished,
        )
        .unwrap();
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Fixture Book").await;
    // Only music is shown.
    ui.click_button("#filters", "Music").await;
    wait_not_listed(&ui, "Fixture Book").await;

    ui.click_button("#filters", "Pick all finished on the watch")
        .await;

    ui.wait_for_text("#tray-remove", "2 files to remove.").await;
    let removal = remove_part(&ui).await;
    assert!(removal.contains("Episode One"), "{removal}");
    assert!(removal.contains("Fixture Book"), "{removal}");
    assert!(!removal.contains("chat"), "{removal}");
    ui.click_button("#filters", "All").await;
    wait_listed(&ui, "Fixture Book").await;
    let mut ticked = ticked_ids(&ui).await;
    ticked.sort();
    assert_eq!(ticked, ["audiobook:Book", "podcast:Show/ep.mp3"]);
    ui.watch.unplug();
    ui.wait_until(
        "the button is off with no watch",
        "[...document.querySelectorAll('#filters button')].some(b => b.innerText.trim() === 'Pick all finished on the watch' && b.disabled)",
        Duration::from_secs(10),
    )
    .await;
    ui.close().await;
}

/// Sends `body` to `path` from the page, as another window of the app
/// would; gives the answer's status code.
async fn post_from_another_window(ui: &Ui, path: &str, body: &str) -> u16 {
    ui.eval(&format!(
        "fetch({}, {{method: 'POST', headers: {{'Content-Type': 'application/json'}}, body: {}}}).then(r => r.status)",
        harness::js_string(path),
        harness::js_string(body)
    ))
    .await
}

/// Whether the tray has an on button `text`.
async fn button_on(ui: &Ui, text: &str) -> bool {
    ui.eval(&format!(
        "[...document.querySelectorAll('#tray button')].some(b => b.innerText.trim() === {} && !b.disabled)",
        harness::js_string(text)
    ))
    .await
}

/// Spec RP5: a copy running (here one another window started) or no
/// watch: Remove is off and the line says why. A removal another window
/// started shows in the tray, and Copy is off while it runs.
#[tokio::test(flavor = "multi_thread")]
async fn remove_is_off_with_the_reason_while_a_copy_runs_or_with_no_watch() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    pick(&ui, &[ALBUM]).await;
    wait_button_on(&ui, "Remove from the watch").await;
    ui.watch.hold_sends(true);

    let started =
        post_from_another_window(&ui, "/api/copy", r#"{"ids": ["music:rain.mp3"]}"#).await;

    assert_eq!(started, 202);
    ui.wait_for_text(
        "#tray-remove",
        "A copy is running. Remove is off until it ends.",
    )
    .await;
    wait_button_off(&ui, "Remove from the watch").await;
    ui.watch.hold_sends(false);
    wait_button_on(&ui, "Remove from the watch").await;

    // A removal from another window: this page follows it, and Copy is off.
    ui.watch.hold_deletes(true);
    let plan: serde_json::Value = ui
        .eval(r#"fetch('/api/remove/plan', {method: 'POST', headers: {'Content-Type': 'application/json'}, body: '{"ids": ["music:Band/First Light"]}'}).then(r => r.json())"#)
        .await;
    let body = serde_json::json!({"ids": [ALBUM], "key": plan["key"]}).to_string();
    assert_eq!(
        post_from_another_window(&ui, "/api/remove", &body).await,
        202
    );
    ui.wait_for_text("#tray", "Cancel after this file").await;
    assert!(!button_on(&ui, "Copy to the watch").await);
    ui.watch.hold_deletes(false);
    ui.wait_for_text("#tray", "1 of 1 removed.").await;
    ui.click_button("#tray", "Close").await;

    // No watch.
    pick(&ui, &["podcast:Show/ep.mp3"]).await;
    wait_button_on(&ui, "Remove from the watch").await;
    ui.watch.unplug();
    ui.wait_for_text("#tray-remove", "Plug in the watch to remove.")
        .await;
    wait_button_off(&ui, "Remove from the watch").await;
    ui.close().await;
}

/// Spec RR5: an unplug during a removal stops it; the result says how many
/// were removed and how many are left, and what is left stays ticked, ready
/// to be removed once the watch is back.
#[tokio::test(flavor = "multi_thread")]
async fn an_unplug_stops_the_removal_and_what_is_left_stays_ticked() {
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Episode One").await;
    ui.watch.unplug_after_deletes(1);

    remove_ticked(&ui, &[ALBUM, "podcast:Show/ep.mp3"], "2 files").await;

    ui.wait_for_text("#tray", "1 of 2 removed, 1 left.").await;
    let tray = ui.text("#tray").await;
    assert!(tray.contains("Stopped: "), "{tray}");
    assert!(tray.contains("What is left stays ticked."), "{tray}");
    assert_eq!(step_of(&ui, "First Light").await, "removed");
    assert_eq!(step_of(&ui, "Episode One").await, "left on the watch");
    ui.wait_until(
        "only the episode is still ticked",
        "(ids => ids.length === 1 && ids[0] === 'podcast:Show/ep.mp3')([...document.querySelectorAll('#list [data-act=\"pick\"][aria-pressed=\"true\"]')].map(b => b.dataset.id))",
        FIVE_SECONDS,
    )
    .await;
    ui.watch.plug_in();
    ui.wait_for_text("#watch", "Episode One").await;
    ui.click_button("#tray", "Close").await;
    ui.wait_for_text("#tray-remove", "1 file to remove.").await;
    wait_button_on(&ui, "Remove from the watch").await;
    ui.close().await;
}

/// Spec RV2: with the place filter on "On the watch" the list is what is on
/// the watch, an episode shows its listening state there, and every row
/// can be ticked for removing, the file that is not in the library too.
#[tokio::test(flavor = "multi_thread")]
async fn on_the_watch_lists_what_is_there_with_the_listening_state_and_every_row_can_be_ticked() {
    let ui = Ui::open(Setup::default()).await;
    ui.store
        .set(
            &["podcast:Show/ep.mp3".to_string()],
            garmin_music_manager::store::Listening::Finished,
        )
        .unwrap();
    wait_listed(&ui, "Rain Song").await;

    ui.click_button("#filters", "On the watch").await;

    wait_not_listed(&ui, "Rain Song").await;
    assert_eq!(
        listening_shown(&ui, "podcast:Show/ep.mp3").await,
        "finished"
    );
    for listed in ["First Light", "Episode One", "mixtape"] {
        assert!(position(&ui, listed).await.is_some(), "{listed}");
    }
    pick(&ui, &[ALBUM, "podcast:Show/ep.mp3"]).await;
    ui.click(&format!(
        "#list [data-act=\"pick-watch\"][data-id={}]",
        harness::js_string(MIXTAPE_ON_WATCH)
    ))
    .await;
    ui.wait_for_text("#tray-remove", "2 files to remove.").await;
    ui.wait_for_text("#tray-remove", "The watch holds the only copy")
        .await;
    // The file not in the library is ticked in the watch pane too: one tick.
    assert_eq!(pane_ticks(&ui, true).await, [MIXTAPE_ON_WATCH]);
    ui.close().await;
}

/// Spec RR2: a file the watch refuses to delete is named with the reason,
/// and the others still go. The watch's folder `Music/Other` is made
/// read-only, so the simulated watch cannot delete the file in it.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_the_watch_refuses_to_delete_is_named_with_the_reason_and_the_rest_goes() {
    use std::os::unix::fs::PermissionsExt;
    let ui = Ui::open(Setup::default()).await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "mixtape").await;
    let other = ui.watch.folder().join("Music/Other");
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o555)).unwrap();
    pick(&ui, &[ALBUM]).await;
    ui.click(&pane_tick(MIXTAPE_ON_WATCH)).await;
    ui.wait_for_text("#tray-remove", "The watch holds the only copy")
        .await;
    ui.click(r#"#tray-remove [data-act="only-copies"]"#).await;

    ui.wait_for_text("#tray-remove", "2 files to remove.").await;
    ui.click_button("#tray-remove", "Remove from the watch")
        .await;
    ui.click_button("#tray-remove", "Yes, remove 2 files").await;

    ui.wait_for_text("#tray", "1 of 2 removed. 1 refused by the watch.")
        .await;
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(step_of(&ui, "First Light").await, "removed");
    let refused = step_of(&ui, "mixtape.ogg").await;
    assert!(
        refused.starts_with("the watch") || refused.contains("refused"),
        "{refused}"
    );
    assert!(on_the_watch(&ui, MIXTAPE_ON_WATCH));
    // What the watch refused stays ticked.
    ui.wait_until(
        "the file the watch refused is still ticked",
        &format!(
            "document.querySelector({}).getAttribute('aria-pressed') === 'true'",
            harness::js_string(&pane_tick(MIXTAPE_ON_WATCH))
        ),
        FIVE_SECONDS,
    )
    .await;
    ui.close().await;
}

/// Saves a PNG of the page scrolled to its top.
async fn shot(ui: &Ui, path: &std::path::Path) {
    let _: bool = ui.eval("(scrollTo(0, 0), true)").await;
    ui.screenshot(path).await;
}

/// Not a check: saves the tray in the states of a removal for the review.
/// Run with `cargo test --test browser -- --ignored --exact
/// screenshots_of_removing_for_the_review`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes the review screenshots under docs/"]
async fn screenshots_of_removing_for_the_review() {
    use std::os::unix::fs::PermissionsExt;
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs/sdlc/03-remove-from-watch/screenshots");
    let mut setup = with_a_list_from_elsewhere();
    setup
        .on_watch
        .push(("Audiobooks/Book/01.m4b".into(), "book.m4b"));
    setup.width = 1280;
    setup.height = 800;
    let ui = Ui::open(setup).await;
    ui.store
        .set(
            &[
                "podcast:Show/ep.mp3".to_string(),
                "audiobook:Book".to_string(),
            ],
            garmin_music_manager::store::Listening::Finished,
        )
        .unwrap();
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Gym").await;

    // both: a partly-there album and a track not on the watch.
    pick(&ui, &[ALBUM, "music:rain.mp3"]).await;
    ui.wait_for_text("#tray-remove", "1 file to remove.").await;
    ui.wait_for_text("#tray", "free after the copy").await;
    shot(&ui, &folder.join("1-copy-and-remove.png")).await;
    // only copies, with their tick set, and a list from elsewhere touched.
    pick(&ui, &["music:rain.mp3"]).await;
    ui.click(&pane_tick(MIXTAPE_ON_WATCH)).await;
    ui.wait_for_text("#tray-remove", "The watch holds the only copy")
        .await;
    shot(&ui, &folder.join("2-only-copy-off.png")).await;
    ui.click(r#"#tray-remove [data-act="only-copies"]"#).await;
    ui.wait_for_text("#tray-remove", "Gym: Names 1 of these")
        .await;
    shot(&ui, &folder.join("3-only-copy-on.png")).await;
    // the second press.
    ui.click_button("#tray-remove", "Remove from the watch")
        .await;
    ui.wait_for_text("#tray-remove", "This cannot be undone")
        .await;
    shot(&ui, &folder.join("4-second-press.png")).await;
    // running, then the result with a file the watch refused.
    let other = ui.watch.folder().join("Music/Other");
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o555)).unwrap();
    ui.watch.hold_deletes(true);
    ui.click_button("#tray-remove", "Yes, remove 2 files").await;
    wait_for_a_held_delete(&ui).await;
    ui.wait_for_text("#tray", "Cancel after this file").await;
    shot(&ui, &folder.join("5-running.png")).await;
    ui.watch.hold_deletes(false);
    ui.wait_for_text("#tray", "refused by the watch").await;
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o755)).unwrap();
    shot(&ui, &folder.join("6-result.png")).await;
    ui.click_button("#tray", "Close").await;
    // pick all finished on the watch.
    ui.click_button("#tray", "Clear").await;
    ui.click_button("#filters", "Pick all finished on the watch")
        .await;
    ui.wait_for_text("#tray-remove", "2 files to remove.").await;
    shot(&ui, &folder.join("7-all-finished.png")).await;
    // no watch.
    ui.watch.unplug();
    ui.wait_for_text("#tray-remove", "Plug in the watch to remove.")
        .await;
    shot(&ui, &folder.join("8-no-watch.png")).await;
    ui.close().await;

    // The common case at both sizes, and the worst case at 1440x900.
    for (width, height, common, worst) in [
        (1280, 800, "9-common-case.png", None),
        (
            1440,
            900,
            "10-common-case-1440.png",
            Some("11-second-press-1440.png"),
        ),
    ] {
        let mut setup = with_a_list_from_elsewhere();
        setup
            .on_watch
            .push(("Audiobooks/Book/01.m4b".into(), "book.m4b"));
        setup
            .on_watch
            .push(("Audiobooks/Single.m4b".into(), "untagged.m4b"));
        setup.width = width;
        setup.height = height;
        let ui = Ui::open(setup).await;
        wait_listed(&ui, "First Light").await;
        ui.wait_for_text("#watch", "Gym").await;
        // Common: what is on the watch, three rows ticked, only the remove part.
        ui.click_button("#filters", "On the watch").await;
        wait_not_listed(&ui, "Rain Song").await;
        pick(
            &ui,
            &[
                "podcast:Show/ep.mp3",
                "audiobook:Book",
                "audiobook:Single.m4b",
            ],
        )
        .await;
        ui.wait_for_text("#tray-remove", "3 files to remove.").await;
        shot(&ui, &folder.join(common)).await;
        if let Some(worst) = worst {
            ui.click_button("#tray", "Clear").await;
            ui.click_button("#filters", "Everything").await;
            wait_listed(&ui, "Rain Song").await;
            pick(&ui, &[ALBUM]).await;
            ui.click(&pane_tick(MIXTAPE_ON_WATCH)).await;
            ui.wait_for_text("#tray-remove", "The watch holds the only copy")
                .await;
            ui.click(r#"#tray-remove [data-act="only-copies"]"#).await;
            ui.wait_for_text("#tray-remove", "Gym: Names 1 of these")
                .await;
            ui.click_button("#tray-remove", "Remove from the watch")
                .await;
            ui.wait_for_text("#tray-remove", "This cannot be undone")
                .await;
            shot(&ui, &folder.join(worst)).await;
        }
        ui.close().await;
    }
}

/// Bead 4vy.9 and spec RV4 (D-94): a playlist's track outside the music
/// folders has no row in the library list; it is ticked in the watch pane,
/// where every file has a tick, and goes as a normal item with the line of
/// the playlist that names it. A file ticked both in the list and in the
/// pane goes once, and both ticks are let go.
#[tokio::test(flavor = "multi_thread")]
async fn a_playlists_track_outside_the_music_folders_is_ticked_in_the_watch_pane_and_removed() {
    const FAR_ON_WATCH: &str = "Music/Far Band/Away/far.mp3";
    const RAIN_ON_WATCH: &str = "Music/Other Band/Second Wind/rain.mp3";
    let ui = Ui::open(Setup {
        config: Some(Box::new(|dir: &std::path::Path| {
            let mut config = common::filter_library(dir);
            let share = dir.join("share");
            let far = common::put(&share, "Elsewhere/far.mp3", "untagged.mp3");
            common::set_tags(&far, "Far Song", "Far Band", "Away");
            let playlists = share.join("Playlists");
            common::put_text(
                &playlists,
                "Far Away.m3u8",
                "../Music/rain.mp3\n../Elsewhere/far.mp3\n../Music/Band/First Light/2.mp3\n",
            );
            config.push_str(&format!(
                "playlists = [{:?}]\n",
                playlists.to_str().unwrap()
            ));
            config
        })),
        ..Setup::default()
    })
    .await;
    wait_listed(&ui, "Far Away").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    pick(&ui, &["playlist:Far Away.m3u8"]).await;
    ui.wait_for_text("#tray", "free after the copy").await;
    ui.click_button("#tray", "Copy to the watch").await;
    ui.wait_for_text("#tray", "1 of 1 copied. 1 playlist written.")
        .await;
    ui.click_button("#tray", "Close").await;
    ui.wait_for_text("#watch", "Far Song").await;

    ui.click(&pane_tick(FAR_ON_WATCH)).await;
    pick(&ui, &["music:rain.mp3"]).await;
    ui.click(&pane_tick(RAIN_ON_WATCH)).await;

    ui.wait_for_text("#tray-remove", "2 files to remove.").await;
    ui.wait_for_text(
        "#tray-remove",
        "Far Away: Will be written again without 2 tracks.",
    )
    .await;
    let removal = remove_part(&ui).await;
    assert!(
        !removal.contains("The watch holds the only copy"),
        "{removal}"
    );
    assert!(removal.contains("far.mp3"), "{removal}");
    assert_eq!(removal.matches("Rain Song").count(), 1, "{removal}");
    ui.click_button("#tray-remove", "Remove from the watch")
        .await;
    ui.click_button("#tray-remove", "Yes, remove 2 files").await;
    ui.wait_for_text("#tray", "2 of 2 removed.").await;
    assert!(!on_the_watch(&ui, FAR_ON_WATCH));
    assert!(!on_the_watch(&ui, RAIN_ON_WATCH));
    ui.wait_until(
        "the watch pane no longer lists the tracks",
        "!document.querySelector('#watch').innerText.includes('Far Song')",
        FIVE_SECONDS,
    )
    .await;
    wait_until_no_pick_is_left(&ui).await;
    ui.click_button("#tray", "Close").await;
    ui.wait_for_text("#tray", "Nothing picked yet.").await;
    assert!(pane_ticks(&ui, true).await.is_empty());
    ui.close().await;
}

/// How many rows of the library list are wholly in view between the top of
/// the window and the tray.
async fn rows_in_view_above_the_tray(ui: &Ui) -> i64 {
    ui.eval(
        "(() => { const tray = document.querySelector('#tray').getBoundingClientRect().top;
           return [...document.querySelectorAll('#list .row')].filter(r => { const b = r.getBoundingClientRect();
             return b.top >= 0 && b.bottom <= tray; }).length; })()",
    )
    .await
}

/// Review of the page: the library list always keeps room for about four
/// rows; the tray takes what is left of the window and scrolls inside
/// itself, with the row of its buttons in view. Here in the worst case:
/// both parts, the only-copy block, a playlist line and the second press,
/// at 1280x800 with the page at its top.
#[tokio::test(flavor = "multi_thread")]
async fn the_list_keeps_room_for_four_rows_above_the_tray() {
    let ui = Ui::open(Setup {
        width: 1280,
        height: 800,
        ..with_a_list_from_elsewhere()
    })
    .await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Gym").await;
    pick(&ui, &[ALBUM]).await;
    ui.click(&pane_tick(MIXTAPE_ON_WATCH)).await;
    ui.wait_for_text("#tray-remove", "The watch holds the only copy")
        .await;
    ui.click(r#"#tray-remove [data-act="only-copies"]"#).await;
    ui.wait_for_text("#tray-remove", "Gym: Names 1 of these")
        .await;

    ui.click_button("#tray-remove", "Remove from the watch")
        .await;
    ui.wait_for_text("#tray-remove", "This cannot be undone")
        .await;

    let _: bool = ui.eval("(scrollTo(0, 0), true)").await;
    let rows = rows_in_view_above_the_tray(&ui).await;
    assert!(rows >= 4, "{rows} rows of the list in view above the tray");
    // The tray scrolls inside itself, and the buttons of the second press
    // are in view.
    let buttons_in_view: bool = ui
        .eval(
            "[...document.querySelectorAll('#tray-remove button')].filter(b => /^(Back|Yes, remove)/.test(b.innerText.trim()))
               .every(b => { const r = b.getBoundingClientRect(); return r.top >= 0 && r.bottom <= innerHeight; })",
        )
        .await;
    assert!(
        buttons_in_view,
        "the buttons of the second press are out of view"
    );
    ui.close().await;
}

// ---------- choosing the library folders (slice 04, WS1 to WS8) ----------

/// The desktop app on a first start: a config file that names no folder,
/// and a home folder with a `Music` folder in it. `choose` stands in for
/// the system's folder dialog.
fn first_start(choose: Option<garmin_music_manager::desktop::ChooseFolder>) -> Setup {
    Setup {
        config: Some(Box::new(|dir| {
            std::fs::create_dir_all(dir.join("home/Music")).unwrap();
            String::new()
        })),
        program: Program::desktop(choose),
        ..Setup::default()
    }
}

/// Whether the folders screen shows, and the panes do not.
const SCREEN_SHOWN: &str = "(() => { const s = document.querySelector('#setup');
    return !!s && !s.hidden && s.offsetParent !== null && document.querySelector('#app').offsetParent === null; })()";

async fn wait_for_the_screen(ui: &Ui) {
    ui.wait_until(
        "the folders screen shows",
        SCREEN_SHOWN,
        Duration::from_secs(10),
    )
    .await;
}

/// The values of the fields of one kind, in order.
async fn fields(ui: &Ui, kind: &str) -> Vec<String> {
    ui.eval(&format!(
        "[...document.querySelectorAll('#setup input[data-kind=\"{kind}\"]')].map(i => i.value)"
    ))
    .await
}

/// Spec WS1: on a first start the desktop app shows the first-start screen
/// instead of the panes: its name, the four kinds (all but music
/// optional), and music filled with the suggestion.
#[tokio::test(flavor = "multi_thread")]
async fn a_first_start_shows_the_first_start_screen_with_the_music_folder_suggested() {
    let ui = Ui::open(first_start(None)).await;

    wait_for_the_screen(&ui).await;

    let screen = ui.text("#setup").await;
    assert!(screen.contains("Wristband"), "{screen}");
    let screen = screen.to_lowercase();
    for kind in ["music", "podcasts", "audiobooks", "playlists"] {
        assert!(screen.contains(kind), "{kind}: {screen}");
    }
    assert_eq!(screen.matches("optional").count(), 3, "{screen}");
    assert!(!screen.contains("garmin"), "{screen}");
    assert_eq!(fields(&ui, "music").await, ["~/Music"]);
    for kind in ["podcasts", "audiobooks", "playlists"] {
        assert_eq!(fields(&ui, kind).await, [""], "{kind}");
    }
    ui.close().await;
}

/// The page's title: "Wristband" in the desktop app, the program's name in
/// the terminal version.
#[tokio::test(flavor = "multi_thread")]
async fn the_title_is_wristband_in_the_desktop_app_and_stays_in_the_terminal_version() {
    let desktop = Ui::open(first_start(None)).await;
    desktop
        .wait_until(
            "the title is Wristband",
            "document.title === 'Wristband'",
            Duration::from_secs(10),
        )
        .await;
    desktop.close().await;

    let terminal = Ui::open(Setup::default()).await;
    wait_listed(&terminal, "mixtape").await;
    let title: String = terminal.eval("document.title").await;
    assert_eq!(title, "garmin-music-manager");
    terminal.close().await;
}

/// The folder dialog's stand-in: answers `answer` and notes each start
/// folder it was opened on.
fn dialog(
    answer: Option<std::path::PathBuf>,
) -> (
    garmin_music_manager::desktop::ChooseFolder,
    std::sync::Arc<std::sync::Mutex<Vec<std::path::PathBuf>>>,
) {
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let noted = asked.clone();
    let choose: garmin_music_manager::desktop::ChooseFolder =
        std::sync::Arc::new(move |start: &std::path::Path| {
            noted.lock().unwrap().push(start.to_path_buf());
            answer.clone()
        });
    (choose, asked)
}

/// Spec WS1: "Choose" opens the folder dialog on the field's folder and
/// puts the folder chosen into the field; a dialog closed without one
/// changes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn choose_puts_the_folder_chosen_into_its_field() {
    let picked = std::path::PathBuf::from("/srv/audio/podcasts");
    let (choose, asked) = dialog(Some(picked.clone()));
    let ui = Ui::open(first_start(Some(choose))).await;
    wait_for_the_screen(&ui).await;

    ui.click("#setup fieldset[data-kind=\"music\"] [data-act=\"choose-folder\"]")
        .await;
    ui.wait_until(
        "the music field holds the folder chosen",
        "document.querySelector('#setup input[data-kind=\"music\"]').value === '/srv/audio/podcasts'",
        Duration::from_secs(10),
    )
    .await;

    let home_music = ui.dir.path().join("home/Music");
    assert_eq!(*asked.lock().unwrap(), [home_music]);
    ui.close().await;
}

/// Spec WS1: a dialog closed without a folder leaves the field as it was.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_dialog_closed_without_a_folder_changes_nothing() {
    let (choose, asked) = dialog(None);
    let ui = Ui::open(first_start(Some(choose))).await;
    wait_for_the_screen(&ui).await;

    ui.click("#setup fieldset[data-kind=\"music\"] [data-act=\"choose-folder\"]")
        .await;
    ui.wait_until(
        "the dialog was opened",
        "document.querySelector('#setup [data-act=\"choose-folder\"]:not([disabled])')",
        Duration::from_secs(10),
    )
    .await;
    while asked.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;

    assert_eq!(fields(&ui, "music").await, ["~/Music"]);
    ui.close().await;
}

/// Spec WS1: without a folder dialog there is no "Choose"; the path is
/// typed.
#[tokio::test(flavor = "multi_thread")]
async fn without_a_folder_dialog_there_is_no_choose_and_the_path_is_typed() {
    let ui = Ui::open(first_start(None)).await;
    wait_for_the_screen(&ui).await;

    let chooses: usize = ui
        .eval("document.querySelectorAll('#setup [data-act=\"choose-folder\"]').length")
        .await;
    ui.click("#setup input[data-kind=\"podcasts\"]").await;
    ui.type_text("~/Pods").await;

    assert_eq!(chooses, 0);
    assert_eq!(fields(&ui, "podcasts").await, ["~/Pods"]);
    ui.close().await;
}

/// The desktop app on a first start with no config file at all, and no
/// `Music` folder at home: nothing is suggested.
fn first_start_without_a_file() -> Setup {
    Setup {
        config: None,
        program: Program::desktop(None),
        ..Setup::default()
    }
}

/// Whether the screen's button `text` (Start, Save) is off.
async fn screen_button_off(ui: &Ui, text: &str) -> bool {
    ui.eval(&format!(
        "(() => {{ const b = [...document.querySelectorAll('#setup button')].find(b => b.innerText.trim() === {});
           return !!b && b.disabled; }})()",
        harness::js_string(text)
    ))
    .await
}

/// Spec WS3: with no folder named, "Start" is off; a path typed turns it
/// on, and emptying the field turns it off again.
#[tokio::test(flavor = "multi_thread")]
async fn start_is_off_while_no_field_holds_a_path() {
    let ui = Ui::open(first_start_without_a_file()).await;
    wait_for_the_screen(&ui).await;
    assert_eq!(fields(&ui, "music").await, [""]);
    assert!(
        screen_button_off(&ui, "Start").await,
        "Start is on with no path"
    );

    ui.click("#setup input[data-kind=\"audiobooks\"]").await;
    ui.type_text("/srv/books").await;
    assert!(
        !screen_button_off(&ui, "Start").await,
        "Start stays off with a path"
    );
    for _ in 0.."/srv/books".len() {
        ui.press("Backspace").await;
    }
    assert!(
        screen_button_off(&ui, "Start").await,
        "Start is on again with no path"
    );
    ui.close().await;
}

/// Spec WS1 with WS3: a folder that comes from "Choose" counts as a path,
/// so "Start" comes on without a key being pressed. Found in review: the
/// button followed typing only.
#[tokio::test(flavor = "multi_thread")]
async fn start_comes_on_when_choose_fills_the_only_path() {
    let (choose, _asked) = dialog(Some(std::path::PathBuf::from("/srv/audio/music")));
    let ui = Ui::open(Setup {
        config: None,
        program: Program::desktop(Some(choose)),
        ..Setup::default()
    })
    .await;
    wait_for_the_screen(&ui).await;
    assert!(
        screen_button_off(&ui, "Start").await,
        "Start is on with no path"
    );

    ui.click("#setup fieldset[data-kind=\"music\"] [data-act=\"choose-folder\"]")
        .await;
    ui.wait_until(
        "the music field holds the folder chosen",
        "document.querySelector('#setup input[data-kind=\"music\"]').value === '/srv/audio/music'",
        Duration::from_secs(10),
    )
    .await;

    ui.wait_until(
        "Start is on with the folder chosen",
        "(() => { const b = document.querySelector('#setup-go'); return !!b && !b.disabled; })()",
        Duration::from_secs(3),
    )
    .await;
    ui.close().await;
}

/// The page's own mark, set once: a reload of the page clears it.
async fn mark_the_page(ui: &Ui) {
    let _: bool = ui.eval("(window.__notReloaded = true)").await;
}

async fn page_not_reloaded(ui: &Ui) -> bool {
    ui.eval("window.__notReloaded === true").await
}

/// Spec WS2: "Start" writes the config file and the usual page shows the
/// library scanned from the folder, without a reload.
#[tokio::test(flavor = "multi_thread")]
async fn start_writes_the_folders_and_the_page_shows_the_library_without_a_reload() {
    let ui = Ui::open(first_start(None)).await;
    common::put(&ui.dir.path().join("home/Music"), "rain.mp3", "rain.mp3");
    wait_for_the_screen(&ui).await;
    mark_the_page(&ui).await;

    ui.click_button("#setup", "Start").await;

    ui.wait_until(
        "the panes show again",
        "document.querySelector('#app').offsetParent !== null && document.querySelector('#setup').hidden",
        Duration::from_secs(10),
    )
    .await;
    wait_listed(&ui, "Rain").await;
    assert!(page_not_reloaded(&ui).await, "the page was loaded again");
    let config = std::fs::read_to_string(ui.dir.path().join("config.toml")).unwrap();
    assert!(config.contains("music = [\"~/Music\"]"), "{config}");
    ui.close().await;
}

/// Spec WS1, WS2: with no config file, a path typed and Enter in its field
/// does what "Start" does.
#[tokio::test(flavor = "multi_thread")]
async fn enter_in_a_field_starts_as_start_does() {
    let ui = Ui::open(first_start_without_a_file()).await;
    let tunes = ui.dir.path().join("tunes");
    common::put(&tunes, "rain.mp3", "rain.mp3");
    wait_for_the_screen(&ui).await;

    ui.click("#setup input[data-kind=\"music\"]").await;
    ui.type_text(tunes.to_str().unwrap()).await;
    ui.press("Enter").await;

    wait_listed(&ui, "Rain").await;
    let config = std::fs::read_to_string(ui.dir.path().join("config.toml")).unwrap();
    assert!(config.contains(tunes.to_str().unwrap()), "{config}");
    ui.close().await;
}

/// Spec WS1: a kind holds several folders: "add a folder" adds a field, a
/// field can be removed, and blank fields are dropped when saving.
#[tokio::test(flavor = "multi_thread")]
async fn a_kind_holds_several_folders_and_blank_fields_are_dropped() {
    let ui = Ui::open(first_start(None)).await;
    let other = ui.dir.path().join("other music");
    common::put(&other, "rain.mp3", "rain.mp3");
    wait_for_the_screen(&ui).await;

    let music = "#setup fieldset[data-kind=\"music\"]";
    ui.click(&format!("{music} [data-act=\"add-folder\"]"))
        .await;
    ui.type_text(other.to_str().unwrap()).await;
    ui.click(&format!("{music} [data-act=\"add-folder\"]"))
        .await;
    ui.type_text("/not/wanted").await;
    assert_eq!(
        fields(&ui, "music").await,
        ["~/Music", other.to_str().unwrap(), "/not/wanted"]
    );
    ui.click(&format!("{music} [data-act=\"drop-folder\"][data-i=\"2\"]"))
        .await;
    assert_eq!(
        fields(&ui, "music").await,
        ["~/Music", other.to_str().unwrap()]
    );
    ui.click("#setup fieldset[data-kind=\"podcasts\"] [data-act=\"add-folder\"]")
        .await;
    ui.click_button("#setup", "Start").await;

    wait_listed(&ui, "Rain").await;
    let config = std::fs::read_to_string(ui.dir.path().join("config.toml")).unwrap();
    assert!(
        config.contains(&format!(
            "music = [\"~/Music\", {:?}]",
            other.to_str().unwrap()
        )),
        "{config}"
    );
    assert!(!config.contains("podcasts = [\"\""), "{config}");
    ui.close().await;
}

/// The text shown at the field of `kind` with index `i`: its refusal.
async fn refusal_at(ui: &Ui, kind: &str, i: usize) -> String {
    ui.text(&format!(
        "#setup fieldset[data-kind=\"{kind}\"] .why[data-i=\"{i}\"]"
    ))
    .await
}

/// Spec WS3: a folder that does not exist is refused at its field with
/// the path and the reason, announced; the screen stays with what was
/// typed, and nothing is written.
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_that_does_not_exist_is_refused_at_its_field_and_nothing_is_written() {
    let ui = Ui::open(first_start(None)).await;
    let config_path = ui.dir.path().join("config.toml");
    let before = std::fs::read_to_string(&config_path).unwrap();
    let gone = ui.dir.path().join("gone");
    wait_for_the_screen(&ui).await;

    ui.click("#setup input[data-kind=\"podcasts\"]").await;
    ui.type_text(gone.to_str().unwrap()).await;
    ui.click_button("#setup", "Start").await;

    ui.wait_for_text("#setup fieldset[data-kind=\"podcasts\"]", "does not exist")
        .await;
    assert_eq!(
        refusal_at(&ui, "podcasts", 0).await,
        format!("{} does not exist.", gone.display())
    );
    assert_eq!(refusal_at(&ui, "music", 0).await, "");
    let announced: bool = ui
        .eval("!!document.querySelector('#setup fieldset[data-kind=\"podcasts\"] .why').closest('[role=alert], [aria-live]')")
        .await;
    assert!(announced, "the refusal is not announced");
    let invalid: String = ui
        .eval("document.querySelector('#setup input[data-kind=\"podcasts\"]').getAttribute('aria-invalid') || ''")
        .await;
    assert_eq!(invalid, "true");
    wait_for_the_screen(&ui).await;
    assert_eq!(fields(&ui, "music").await, ["~/Music"]);
    assert_eq!(fields(&ui, "podcasts").await, [gone.to_str().unwrap()]);
    assert_eq!(std::fs::read_to_string(&config_path).unwrap(), before);
    ui.close().await;
}

/// Whether these tests run as root, who may write where the permissions
/// say no.
fn is_root() -> bool {
    std::process::Command::new("id")
        .arg("-u")
        .output()
        .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "0")
}

/// A folder made read-only, writable again when dropped (also when a flow
/// fails, so its temp folder can be cleaned up).
struct ReadOnly(std::path::PathBuf);

impl ReadOnly {
    fn make(folder: &std::path::Path) -> ReadOnly {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o555)).unwrap();
        ReadOnly(folder.to_path_buf())
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

/// Spec WS6: when the config file cannot be written, the screen says so
/// with the file's path, as the app words it, and keeps what was typed;
/// the file stays as it was.
#[tokio::test(flavor = "multi_thread")]
async fn when_the_config_file_cannot_be_written_the_screen_names_it_and_keeps_the_fields() {
    if is_root() {
        println!("NOT RUN: root may write into a read-only folder");
        return;
    }
    let ui = Ui::open(first_start(None)).await;
    let config_path = ui.dir.path().join("config.toml");
    let before = std::fs::read_to_string(&config_path).unwrap();
    wait_for_the_screen(&ui).await;
    let closed = ReadOnly::make(ui.dir.path());

    ui.click_button("#setup", "Start").await;
    ui.wait_for_text("#setup-error", "Cannot write the config file")
        .await;
    drop(closed);

    let line = ui.text("#setup-error").await;
    assert!(
        line.starts_with(&format!(
            "Cannot write the config file {}: ",
            config_path.display()
        )),
        "{line}"
    );
    assert!(
        line.trim_end().ends_with("The folders stay as they were."),
        "{line}"
    );
    let announced: bool = ui
        .eval("document.querySelector('#setup-error').getAttribute('role') === 'alert'")
        .await;
    assert!(announced);
    wait_for_the_screen(&ui).await;
    assert_eq!(fields(&ui, "music").await, ["~/Music"]);
    assert_eq!(std::fs::read_to_string(&config_path).unwrap(), before);
    ui.close().await;
}

/// The desktop app over the filter library (see `common::filter_library`).
fn desktop_over_the_library() -> Setup {
    Setup {
        program: Program::desktop(None),
        ..Setup::default()
    }
}

/// Whether the element `selector` names has the focus.
async fn has_focus(ui: &Ui, selector: &str) -> bool {
    ui.eval(&format!(
        "document.activeElement === document.querySelector({})",
        harness::js_string(selector)
    ))
    .await
}

/// Clicks "Folders" in the library pane and waits for the screen.
async fn open_folders(ui: &Ui) {
    // What is shown ("Folders" and the mark of a control that opens
    // something) and what is read out.
    let (shown, name): (String, String) = ui
        .eval(
            "(() => { const b = document.querySelector('#folders-open');
               return [b.textContent, b.getAttribute('aria-label')]; })()",
        )
        .await;
    assert_eq!(shown, "Folders \u{25b8}");
    assert_eq!(name, "Folders");
    ui.click("#folders-open").await;
    wait_for_the_screen(ui).await;
}

/// Spec WS4: "Folders" opens the same screen with the folders in use and
/// the focus in the first field; Save puts new folders in place, the
/// screen closes, the library pane follows the new scan, and the focus
/// goes back to "Folders".
#[tokio::test(flavor = "multi_thread")]
async fn folders_opens_the_screen_with_the_folders_in_use_and_save_shows_the_new_library() {
    let ui = Ui::open(desktop_over_the_library()).await;
    let share = ui.dir.path().join("share");
    let other = ui.dir.path().join("other");
    common::put(&other, "rain.mp3", "rain.mp3");
    wait_listed(&ui, "Fixture Book").await;
    mark_the_page(&ui).await;

    open_folders(&ui).await;
    assert_eq!(
        fields(&ui, "music").await,
        [share.join("Music").to_str().unwrap()]
    );
    assert_eq!(
        fields(&ui, "audiobooks").await,
        [share.join("Books").to_str().unwrap()]
    );
    assert_eq!(fields(&ui, "playlists").await, [""]);
    assert!(has_focus(&ui, "#setup input[data-kind=\"music\"]").await);
    let screen = ui.text("#setup").await;
    assert!(
        screen.contains("Save") && screen.contains("Cancel"),
        "{screen}"
    );

    let _: bool = ui
        .eval(&format!(
            "(() => {{ const f = document.querySelector('#setup input[data-kind=\"music\"]'); f.value = {}; f.dispatchEvent(new Event('input', {{bubbles: true}})); return true; }})()",
            harness::js_string(other.to_str().unwrap())
        ))
        .await;
    ui.click_button("#setup", "Save").await;

    wait_not_listed(&ui, "First Light").await;
    wait_listed(&ui, "Rain").await;
    assert!(page_not_reloaded(&ui).await, "the page was loaded again");
    assert!(
        has_focus(&ui, "#folders-open").await,
        "the focus is not on Folders"
    );
    ui.close().await;
}

/// Spec WS4: Escape and "Cancel" close the screen without saving; the
/// focus goes back to "Folders".
#[tokio::test(flavor = "multi_thread")]
async fn escape_and_cancel_close_the_folders_screen_without_saving() {
    let ui = Ui::open(desktop_over_the_library()).await;
    let config_path = ui.dir.path().join("config.toml");
    let before = std::fs::read_to_string(&config_path).unwrap();
    wait_listed(&ui, "Fixture Book").await;

    open_folders(&ui).await;
    ui.type_text("/elsewhere").await;
    ui.press("Escape").await;
    ui.wait_until(
        "the panes show again",
        "document.querySelector('#app').offsetParent !== null",
        Duration::from_secs(5),
    )
    .await;
    assert!(
        has_focus(&ui, "#folders-open").await,
        "Escape: the focus is not on Folders"
    );

    open_folders(&ui).await;
    ui.click_button("#setup", "Cancel").await;
    ui.wait_until(
        "the panes show again",
        "document.querySelector('#app').offsetParent !== null",
        Duration::from_secs(5),
    )
    .await;
    assert!(
        has_focus(&ui, "#folders-open").await,
        "Cancel: the focus is not on Folders"
    );
    assert_eq!(std::fs::read_to_string(&config_path).unwrap(), before);
    open_folders(&ui).await;
    assert_eq!(
        fields(&ui, "music").await,
        [ui.dir.path().join("share/Music").to_str().unwrap()]
    );
    ui.close().await;
}

/// Spec WS4: after a change of folders nothing stays ticked: the ids of
/// the old library's picks mean nothing in the new one, even when a new
/// folder has a file of the same name.
#[tokio::test(flavor = "multi_thread")]
async fn after_a_change_of_folders_nothing_stays_picked() {
    let ui = Ui::open(desktop_over_the_library()).await;
    let other = ui.dir.path().join("other");
    common::put(&other, "rain.mp3", "rain.mp3");
    wait_listed(&ui, "Fixture Book").await;
    pick(&ui, &["music:rain.mp3", "audiobook:Book"]).await;
    ui.click(&format!(
        "#watch [data-act=\"pick-watch\"][data-id={}]",
        harness::js_string("Music/Other/mixtape.ogg")
    ))
    .await;
    ui.wait_for_text("#tray", "2 picked").await;

    open_folders(&ui).await;
    let _: bool = ui
        .eval(&format!(
            "(() => {{ const f = document.querySelector('#setup input[data-kind=\"music\"]'); f.value = {}; f.dispatchEvent(new Event('input', {{bubbles: true}})); return true; }})()",
            harness::js_string(other.to_str().unwrap())
        ))
        .await;
    ui.click_button("#setup", "Save").await;
    wait_not_listed(&ui, "First Light").await;

    ui.wait_for_text("#tray", "Nothing picked yet.").await;
    let pressed: Vec<String> = ui
        .eval("[...document.querySelectorAll('#app [aria-pressed=\"true\"].pick')].map(b => b.dataset.id)")
        .await;
    assert!(pressed.is_empty(), "{pressed:?}");
    ui.close().await;
}

/// Spec WS5: while a copy runs, the screen says the folders cannot be
/// changed and "Save" is off; once the copy ends, the line goes and
/// "Save" is on, without a reload.
#[tokio::test(flavor = "multi_thread")]
async fn while_a_copy_runs_the_folders_screen_says_so_and_save_is_off_until_it_ends() {
    let ui = Ui::open(desktop_over_the_library()).await;
    wait_listed(&ui, "Fixture Book").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    pick(&ui, &["music:rain.mp3"]).await;
    ui.wait_for_text("#tray", "free after the copy").await;
    ui.watch.hold_sends(true);
    ui.click_button("#tray", "Copy to the watch").await;
    wait_for_step(&ui, "Rain Song", "copying").await;
    mark_the_page(&ui).await;

    open_folders(&ui).await;
    ui.wait_for_text(
        "#setup",
        "A copy is running. The folders can be changed once it ends.",
    )
    .await;
    assert!(
        screen_button_off(&ui, "Save").await,
        "Save is on while a copy runs"
    );
    ui.watch.hold_sends(false);

    ui.wait_until(
        "the line goes and Save is on",
        "!document.querySelector('#setup').innerText.includes('A copy is running') && !document.querySelector('#setup-go').disabled",
        Duration::from_secs(10),
    )
    .await;
    assert!(page_not_reloaded(&ui).await, "the page was loaded again");
    ui.close().await;
}

/// Where the search field, the filters and the list start, in pixels.
async fn library_layout(ui: &Ui) -> Vec<f64> {
    ui.eval("['#q', '#filters', '#list'].map(s => document.querySelector(s).getBoundingClientRect().top)")
        .await
}

/// Spec WS8: the terminal version offers none of this: with no config
/// file there is no first-start screen and no "Folders", and the page says
/// where to create the file, as before.
#[tokio::test(flavor = "multi_thread")]
async fn the_terminal_version_shows_no_first_start_screen_and_no_folders() {
    let ui = Ui::open(Setup {
        config: None,
        ..Setup::default()
    })
    .await;

    ui.wait_for_text("#libnotes", "No config file at").await;
    ui.wait_for_text("#list", "mixtape").await;
    // Long enough for the folders' answer to have come.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let folders_shown: bool = ui
        .eval("!!document.querySelector('#folders-open') && document.querySelector('#folders-open').offsetParent !== null")
        .await;
    assert!(!folders_shown, "the terminal version shows Folders");
    let screen_shown: bool = ui.eval(SCREEN_SHOWN).await;
    assert!(
        !screen_shown,
        "the terminal version shows the folders screen"
    );
    let line = ui.text("#libnotes").await;
    assert!(line.contains("Create that file"), "{line}");
    ui.close().await;
}

/// Spec WS4: "Folders" sits in the library pane without moving the search
/// field, the filters or the list.
#[tokio::test(flavor = "multi_thread")]
async fn folders_moves_nothing_in_the_library_pane() {
    let terminal = Ui::open(Setup::default()).await;
    wait_listed(&terminal, "Fixture Book").await;
    let without = library_layout(&terminal).await;
    terminal.close().await;

    let desktop = Ui::open(desktop_over_the_library()).await;
    wait_listed(&desktop, "Fixture Book").await;
    desktop
        .wait_until(
            "Folders shows",
            "document.querySelector('#folders-open').offsetParent !== null",
            Duration::from_secs(5),
        )
        .await;
    let with = library_layout(&desktop).await;
    desktop.close().await;

    assert_eq!(with, without);
}

/// A library in the test's home folder, named from it (`~/Music`, ...), as
/// the folders screen writes it: two music folders and a podcast folder.
fn home_library(dir: &std::path::Path) -> String {
    let home = dir.join("home");
    common::put(&home.join("Music"), "Band/First Light/1.mp3", "morning.mp3");
    common::put(&home.join("Music"), "rain.mp3", "rain.mp3");
    common::put(
        &home.join("Shared/Music"),
        "Other/evening.mp3",
        "evening.mp3",
    );
    common::put(&home.join("Podcasts"), "Show/ep.mp3", "episode.mp3");
    "[library]\nmusic = [\"~/Music\", \"~/Shared/Music\"]\npodcasts = [\"~/Podcasts\"]\n"
        .to_string()
}

/// Not a check: saves the folders screen in its states for the review.
/// Run with `cargo test --test browser -- --ignored --exact
/// screenshots_of_the_folders_screen_for_the_review`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "writes the review screenshots under docs/"]
async fn screenshots_of_the_folders_screen_for_the_review() {
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("docs/sdlc/04-desktop-app/screenshots");
    let (choose, _asked) = dialog(None);

    // A first start, the suggestion filled in; then a refusal; then Start.
    let ui = Ui::open(first_start(Some(choose))).await;
    common::put(&ui.dir.path().join("home/Music"), "rain.mp3", "rain.mp3");
    wait_for_the_screen(&ui).await;
    shot(&ui, &folder.join("1-first-start.png")).await;
    ui.click("#setup input[data-kind=\"podcasts\"]").await;
    ui.type_text("~/Podcasts").await;
    ui.click_button("#setup", "Start").await;
    ui.wait_for_text("#setup fieldset[data-kind=\"podcasts\"]", "does not exist")
        .await;
    shot(&ui, &folder.join("2-first-start-refused.png")).await;
    for _ in 0.."~/Podcasts".len() {
        ui.press("Backspace").await;
    }
    ui.click_button("#setup", "Start").await;
    wait_listed(&ui, "Rain").await;
    shot(&ui, &folder.join("3-after-start.png")).await;
    ui.close().await;

    // The usual page with "Folders"; the screen with several folders; and
    // while a copy runs.
    let ui = Ui::open(Setup {
        config: Some(Box::new(home_library)),
        program: Program::desktop(None),
        ..Setup::default()
    })
    .await;
    wait_listed(&ui, "Rain").await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    shot(&ui, &folder.join("4-folders-in-the-library-pane.png")).await;
    open_folders(&ui).await;
    shot(&ui, &folder.join("5-folders-screen.png")).await;
    ui.press("Escape").await;
    pick(&ui, &["music:rain.mp3"]).await;
    ui.wait_for_text("#tray", "free after the copy").await;
    ui.watch.hold_sends(true);
    ui.click_button("#tray", "Copy to the watch").await;
    wait_for_step(&ui, "Rain Song", "copying").await;
    open_folders(&ui).await;
    ui.wait_for_text("#setup", "A copy is running").await;
    shot(&ui, &folder.join("6-folders-screen-while-a-copy-runs.png")).await;
    ui.watch.hold_sends(false);
    ui.close().await;

    // The config file cannot be written.
    if is_root() {
        println!("NOT RUN: root may write into a read-only folder");
    } else {
        let ui = Ui::open(first_start(None)).await;
        wait_for_the_screen(&ui).await;
        let closed = ReadOnly::make(ui.dir.path());
        ui.click_button("#setup", "Start").await;
        ui.wait_for_text("#setup-error", "Cannot write the config file")
            .await;
        drop(closed);
        shot(&ui, &folder.join("7-config-file-not-written.png")).await;
        ui.close().await;
    }

    // The terminal version with no config file: as before.
    let ui = Ui::open(Setup {
        config: None,
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#libnotes", "No config file at").await;
    wait_listed(&ui, "mixtape").await;
    shot(&ui, &folder.join("8-terminal-version-no-config-file.png")).await;
    ui.close().await;
}

// ---------- a folder on the watch as one row ----------

const FIRST_LIGHT: &str = "Music/Band/First Light";

/// The default watch with the album's three tracks in its folder (the
/// FLAC one is not in the library), and a second file directly in `Music/`.
fn an_album_on_the_watch() -> Setup {
    let mut setup = Setup::default();
    setup.on_watch.extend([
        (format!("{FIRST_LIGHT}/evening.mp3"), "evening.mp3"),
        (format!("{FIRST_LIGHT}/flac.flac"), "tagged.flac"),
        ("Music/rain.mp3".into(), "rain.mp3"),
        ("Music/loose.ogg".into(), "untagged.ogg"),
    ]);
    setup
}

/// The selector of the control `act` of the group in the watch folder
/// `folder`.
fn group(act: &str, folder: &str) -> String {
    format!(
        "#watch [data-act=\"{act}\"][data-id={}]",
        harness::js_string(folder)
    )
}

/// The text of the row of the group in `folder`, in lower case; "" when
/// there is none.
async fn group_row(ui: &Ui, folder: &str) -> String {
    ui.eval(&format!(
        "(b => b ? b.closest('.row').innerText.toLowerCase() : '')(document.querySelector({}))",
        harness::js_string(&group("open-watch-group", folder))
    ))
    .await
}

/// An attribute of the control `act` of the group in `folder`; "" when
/// there is no such control or attribute.
async fn group_attr(ui: &Ui, act: &str, folder: &str, name: &str) -> String {
    ui.eval(&format!(
        "(b => (b && b.getAttribute({})) || '')(document.querySelector({}))",
        harness::js_string(name),
        harness::js_string(&group(act, folder))
    ))
    .await
}

/// Whether the watch pane has a tick for the file at `path`.
async fn has_pane_tick(ui: &Ui, path: &str) -> bool {
    ui.eval(&format!(
        "!!document.querySelector({})",
        harness::js_string(&pane_tick(path))
    ))
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn files_in_one_folder_on_the_watch_are_one_row_with_the_album_the_artist_the_count_and_the_size()
 {
    let ui = Ui::open(an_album_on_the_watch()).await;
    ui.wait_for_text("#watch", "Episode One").await;

    let row = group_row(&ui, FIRST_LIGHT).await;
    assert!(row.starts_with("first light"), "{row}");
    assert!(row.contains('▸'), "{row}");
    assert!(
        row.contains("fixture band · 3 tracks · 1 not in the library"),
        "{row}"
    );
    // 1472 + 1472 + 12068 bytes.
    assert!(row.contains("15.0 kb"), "{row}");
    // The second line is shown whole in the narrow pane, on two lines when
    // it must be: its end says how many files are not in the library.
    let cut: bool = ui
        .eval(&format!(
            "(b => (s => s.scrollWidth > s.clientWidth)(b.querySelector('.sub')))(document.querySelector({}))",
            harness::js_string(&group("open-watch-group", FIRST_LIGHT))
        ))
        .await;
    assert!(!cut, "the group's second line is cut off: {row}");
    // The tick is as easy to hit as a row's own: as high as the row and
    // wider than its box.
    let (wide, high, row_high): (f64, f64, f64) = ui
        .eval(&format!(
            "(b => [b.getBoundingClientRect().width, b.getBoundingClientRect().height,
                    b.closest('.row').getBoundingClientRect().height])(document.querySelector({}))",
            harness::js_string(&group("pick-watch-group", FIRST_LIGHT))
        ))
        .await;
    assert!(
        wide >= 30.0 && high >= row_high - 6.0,
        "the group's tick is {wide} x {high} in a row {row_high} high"
    );
    assert_eq!(
        group_attr(&ui, "open-watch-group", FIRST_LIGHT, "aria-expanded").await,
        "false"
    );
    for file in ["morning.mp3", "evening.mp3", "flac.flac"] {
        let path = format!("{FIRST_LIGHT}/{file}");
        assert!(!has_pane_tick(&ui, &path).await, "{path} has a tick");
    }
    assert_eq!(row_text(&ui, "#watch", "Evening Song").await, "");
    // A file alone in its folder and the files directly in Music/ are rows
    // of their own.
    for path in [MIXTAPE_ON_WATCH, "Music/rain.mp3", "Music/loose.ogg"] {
        assert!(has_pane_tick(&ui, path).await, "{path} has no tick");
    }
    assert!(
        row_text(&ui, "#watch", "Rain Song")
            .await
            .contains("other band")
    );
    // The label counts the files: the watch's limit counts files.
    let watch = ui.text("#watch").await.to_lowercase();
    assert!(watch.contains("music · 6"), "{watch}");
    ui.close().await;
}

/// Whether the group in `folder` is open: its name says so.
fn group_open(folder: &str) -> String {
    format!(
        "(b => b && b.getAttribute('aria-expanded') === 'true')(document.querySelector({}))",
        harness::js_string(&group("open-watch-group", folder))
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_on_the_watch_opens_to_its_files_each_with_a_tick_and_stays_open_when_the_pane_is_drawn_again()
 {
    let ui = Ui::open(an_album_on_the_watch()).await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Episode One").await;

    ui.click(&group("open-watch-group", FIRST_LIGHT)).await;

    ui.wait_until("the album is open", &group_open(FIRST_LIGHT), FIVE_SECONDS)
        .await;
    let row = group_row(&ui, FIRST_LIGHT).await;
    assert!(row.contains('▾') && !row.contains('▸'), "{row:?}");
    let ticks = pane_ticks(&ui, false).await;
    let album: Vec<&String> = ticks
        .iter()
        .filter(|p| p.starts_with(FIRST_LIGHT))
        .collect();
    assert_eq!(
        album,
        [
            &format!("{FIRST_LIGHT}/evening.mp3"),
            &format!("{FIRST_LIGHT}/flac.flac"),
            &format!("{FIRST_LIGHT}/morning.mp3")
        ]
    );
    let evening = row_text(&ui, "#watch", "Evening Song").await;
    assert!(evening.contains("1.5 kb"), "{evening}");
    // Each opened row is the file's own: here the FLAC one says it is not
    // in the library, as the others are.
    assert!(
        row_text(&ui, "#watch", "Flac Song")
            .await
            .contains("not in the library")
    );
    assert!(!evening.contains("not in the library"), "{evening}");

    // Drawn again after a tick and after a copy, it stays open.
    ui.click(&pane_tick(MIXTAPE_ON_WATCH)).await;
    ui.wait_until(
        "the mixtape is ticked",
        &format!(
            "document.querySelector({}).getAttribute('aria-pressed') === 'true'",
            harness::js_string(&pane_tick(MIXTAPE_ON_WATCH))
        ),
        FIVE_SECONDS,
    )
    .await;
    assert!(ui.eval::<bool>(&group_open(FIRST_LIGHT)).await);
    ui.click(&pane_tick(MIXTAPE_ON_WATCH)).await;
    pick(&ui, &["audiobook:Book"]).await;
    ui.wait_for_text("#tray", "free after the copy").await;
    ui.click_button("#tray", "Copy to the watch").await;
    ui.wait_for_text("#tray", "1 of 1 copied.").await;
    ui.wait_until(
        "the watch pane counts the book",
        "document.querySelector('#watch').innerText.toLowerCase().includes('audiobooks · 1')",
        FIVE_SECONDS,
    )
    .await;
    assert!(ui.eval::<bool>(&group_open(FIRST_LIGHT)).await);
    assert!(has_pane_tick(&ui, &format!("{FIRST_LIGHT}/morning.mp3")).await);

    ui.click(&group("open-watch-group", FIRST_LIGHT)).await;

    ui.wait_until(
        "the album is closed",
        &format!("!{}", group_open(FIRST_LIGHT)),
        FIVE_SECONDS,
    )
    .await;
    assert!(!has_pane_tick(&ui, &format!("{FIRST_LIGHT}/morning.mp3")).await);
    ui.close().await;
}

/// Waits until the group's tick in `folder` is `pressed` ("true", "mixed",
/// "false").
async fn wait_group_tick(ui: &Ui, folder: &str, pressed: &str) {
    ui.wait_until(
        &format!("the tick of {folder} is {pressed}"),
        &format!(
            "(b => b && b.getAttribute('aria-pressed') === {})(document.querySelector({}))",
            harness::js_string(pressed),
            harness::js_string(&group("pick-watch-group", folder))
        ),
        FIVE_SECONDS,
    )
    .await;
}

/// The lines of the tray's removal part for what goes, each as its name
/// and its count; a line of what the watch holds as the only copy starts
/// with "only copy: ".
async fn going_lines(ui: &Ui) -> Vec<String> {
    ui.eval(
        "[...document.querySelectorAll('#tray-remove .steps.going .step')].map(s =>
           (s.closest('.only') ? 'only copy: ' : '') + s.innerText.replace(/\\s+/g, ' ').trim())",
    )
    .await
}

/// The lines of a removal in the tray, each as its name and its step.
async fn removal_lines(ui: &Ui) -> Vec<String> {
    ui.eval(
        "[...document.querySelectorAll('#tray .steps:not(.going) .step')].map(s => s.innerText.replace(/\\s+/g, ' ').trim())",
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tick_of_a_folder_on_the_watch_ticks_all_its_files_and_they_can_be_removed() {
    let ui = Ui::open(an_album_on_the_watch()).await;
    wait_listed(&ui, "First Light").await;
    ui.wait_for_text("#watch", "Episode One").await;
    let album = [
        format!("{FIRST_LIGHT}/evening.mp3"),
        format!("{FIRST_LIGHT}/flac.flac"),
        format!("{FIRST_LIGHT}/morning.mp3"),
    ];
    assert_eq!(
        group_attr(&ui, "pick-watch-group", FIRST_LIGHT, "aria-label").await,
        "Tick all of First Light"
    );

    ui.click(&group("pick-watch-group", FIRST_LIGHT)).await;

    wait_group_tick(&ui, FIRST_LIGHT, "true").await;
    // The FLAC track is the watch's only copy: it goes with its own tick.
    ui.wait_for_text("#tray-remove", "The watch holds the only copy")
        .await;
    ui.wait_for_text("#tray-remove", "2 files to remove.").await;
    // Ticked whole, the folder is one line with its number of files; its
    // one file that the watch holds the only copy of is named.
    assert_eq!(
        going_lines(&ui).await,
        ["First Light 2 files", "only copy: flac.flac 1 file"]
    );
    ui.click(r#"#tray-remove [data-act="only-copies"]"#).await;
    ui.wait_for_text("#tray-remove", "3 files to remove.").await;
    ui.click(&group("open-watch-group", FIRST_LIGHT)).await;
    ui.wait_until("the album is open", &group_open(FIRST_LIGHT), FIVE_SECONDS)
        .await;
    assert_eq!(pane_ticks(&ui, true).await, album);
    // One file unticked: the group is partly ticked and says so.
    ui.click(&pane_tick(&album[0])).await;
    wait_group_tick(&ui, FIRST_LIGHT, "mixed").await;
    let row = group_row(&ui, FIRST_LIGHT).await;
    assert!(row.contains("2 of 3 tracks ticked"), "{row}");
    ui.wait_for_text("#tray-remove", "1 file to remove.").await;
    // Partly ticked, each file is a line of its own.
    assert_eq!(
        going_lines(&ui).await,
        ["morning.mp3 1 file", "only copy: flac.flac 1 file"]
    );
    // Partly ticked, a click ticks all; all ticked, a click unticks all.
    ui.click(&group("pick-watch-group", FIRST_LIGHT)).await;
    wait_group_tick(&ui, FIRST_LIGHT, "true").await;
    ui.click(&group("pick-watch-group", FIRST_LIGHT)).await;
    wait_group_tick(&ui, FIRST_LIGHT, "false").await;
    assert!(pane_ticks(&ui, true).await.is_empty());
    let row = group_row(&ui, FIRST_LIGHT).await;
    assert!(row.contains("fixture band · 3 tracks"), "{row}");

    // Ticked again, the group goes from the watch.
    ui.click(&group("pick-watch-group", FIRST_LIGHT)).await;
    ui.click(r#"#tray-remove [data-act="only-copies"]"#).await;
    ui.wait_for_text("#tray-remove", "3 files to remove.").await;
    wait_button_on(&ui, "Remove from the watch").await;
    ui.watch.hold_deletes(true);
    ui.click_button("#tray-remove", "Remove from the watch")
        .await;
    ui.click_button("#tray-remove", "Yes, remove 3 files").await;
    // While the removal runs the group's tick is off, like every tick, and
    // its name still opens and closes it.
    wait_for_a_held_delete(&ui).await;
    ui.wait_until(
        "the group's tick is off while the removal runs",
        &format!(
            "(b => b && b.disabled)(document.querySelector({}))",
            harness::js_string(&group("pick-watch-group", FIRST_LIGHT))
        ),
        FIVE_SECONDS,
    )
    .await;
    ui.click(&group("open-watch-group", FIRST_LIGHT)).await;
    ui.wait_until(
        "the album closes while the removal runs",
        &format!("!{}", group_open(FIRST_LIGHT)),
        FIVE_SECONDS,
    )
    .await;
    ui.watch.hold_deletes(false);
    ui.wait_for_text("#tray", "3 of 3 removed.").await;
    for path in &album {
        assert!(!on_the_watch(&ui, path), "{path} is still on the watch");
    }
    assert_eq!(
        removal_lines(&ui).await,
        ["First Light removed", "flac.flac removed"]
    );
    ui.wait_until(
        "the album's row is gone",
        &format!(
            "!document.querySelector({})",
            harness::js_string(&group("open-watch-group", FIRST_LIGHT))
        ),
        FIVE_SECONDS,
    )
    .await;
    assert!(has_pane_tick(&ui, MIXTAPE_ON_WATCH).await);
    // Closed, nothing of the folder is still ticked.
    ui.click_button("#tray", "Close").await;
    ui.wait_until(
        "the tray has no removal part",
        "!document.querySelector('#tray-remove').innerText.trim()",
        FIVE_SECONDS,
    )
    .await;
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_folder_on_the_watch_without_one_album_is_named_by_the_folder_and_names_its_various_artists()
 {
    // No "/" in it, so it can be a folder name too.
    const HOSTILE: &str = r#"<img src=x onerror="window.__ran=1">"#;
    let mut setup = Setup::default();
    setup.on_watch.extend([
        ("Music/Tapes/Demo/a.mp3".into(), "untagged.mp3"),
        ("Music/Tapes/Demo/b.mp3".into(), "untagged.mp3"),
        ("Music/Mix/Summer/morning.mp3".into(), "morning.mp3"),
        ("Music/Mix/Summer/rain.mp3".into(), "rain.mp3"),
        (format!("Music/{HOSTILE}/a.mp3"), "untagged.mp3"),
        (format!("Music/{HOSTILE}/b.mp3"), "untagged.mp3"),
    ]);
    setup.prepare = Some(Box::new(|watch| {
        for file in ["1.mp3", "2.mp3"] {
            let track = common::put(
                watch.folder(),
                &format!("Music/Tagged/{file}"),
                "morning.mp3",
            );
            common::set_tags(&track, HOSTILE, HOSTILE, HOSTILE);
        }
    }));
    let ui = Ui::open(setup).await;
    ui.wait_for_text("#watch", "Episode One").await;

    let demo = group_row(&ui, "Music/Tapes/Demo").await;
    assert!(demo.starts_with("demo"), "{demo}");
    assert!(demo.contains("2 tracks · not in the library"), "{demo}");
    let summer = group_row(&ui, "Music/Mix/Summer").await;
    assert!(summer.starts_with("summer"), "{summer}");
    assert!(summer.contains("various artists · 2 tracks"), "{summer}");
    // Opened, each track names its artist.
    ui.click(&group("open-watch-group", "Music/Mix/Summer"))
        .await;
    ui.wait_until(
        "the mix is open",
        &group_open("Music/Mix/Summer"),
        FIVE_SECONDS,
    )
    .await;
    assert!(
        row_text(&ui, "#watch", "Morning Song")
            .await
            .contains("fixture band")
    );
    assert!(
        row_text(&ui, "#watch", "Rain Song")
            .await
            .contains("other band")
    );
    // A folder name or tags that look like HTML are text, closed and open.
    let closed = r#"#watch [data-act="open-watch-group"][aria-expanded="false"]"#;
    for left in (0..3).rev() {
        ui.click(closed).await;
        ui.wait_until(
            &format!("{left} groups are closed"),
            &format!(
                "document.querySelectorAll({}).length === {left}",
                harness::js_string(closed)
            ),
            FIVE_SECONDS,
        )
        .await;
    }
    let rows: Vec<String> = ui
        .eval("[...document.querySelectorAll('#watch .row')].map(r => r.innerText)")
        .await;
    let shown = rows.iter().filter(|r| r.contains("<img src=x")).count();
    // The folder's row, the tagged group's row and its two tracks.
    assert_eq!(shown, 4, "{rows:#?}");
    assert!(
        !ui.eval::<bool>("window.__ran !== undefined").await,
        "a name or tag ran as script"
    );
    let planted: i64 = ui
        .eval("document.querySelectorAll('img[src=\"x\"]').length")
        .await;
    assert_eq!(planted, 0, "a name or tag became an element");
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_episodes_of_one_show_and_the_files_of_one_book_are_one_row_each() {
    let mut setup = Setup::default();
    setup.on_watch.extend([
        ("Podcasts/Show/chat.mp3".into(), "untagged.mp3"),
        ("Audiobooks/Book/01.m4b".into(), "book.m4b"),
        ("Audiobooks/Book/02.m4b".into(), "untagged.m4b"),
    ]);
    let ui = Ui::open(setup).await;
    ui.wait_for_text("#watch", "Simulated watch").await;
    ui.wait_until(
        "the pane shows the show",
        &format!(
            "!!document.querySelector({})",
            harness::js_string(&group("open-watch-group", "Podcasts/Show"))
        ),
        Duration::from_secs(10),
    )
    .await;

    // Only one of the episodes carries the show's name: named by the folder.
    let show = group_row(&ui, "Podcasts/Show").await;
    assert!(show.starts_with("show"), "{show}");
    assert!(show.contains("2 episodes"), "{show}");
    assert!(!show.contains("not in the library"), "{show}");
    let book = group_row(&ui, "Audiobooks/Book").await;
    assert!(book.starts_with("book"), "{book}");
    assert!(book.contains("2 files · 1 not in the library"), "{book}");
    let watch = ui.text("#watch").await.to_lowercase();
    assert!(watch.contains("podcasts · 2"), "{watch}");
    assert!(watch.contains("audiobooks · 2"), "{watch}");

    // Partly ticked, it counts in episodes too.
    ui.click(&group("pick-watch-group", "Podcasts/Show")).await;
    wait_group_tick(&ui, "Podcasts/Show", "true").await;
    ui.click(&group("open-watch-group", "Podcasts/Show")).await;
    ui.click(&pane_tick("Podcasts/Show/chat.mp3")).await;
    wait_group_tick(&ui, "Podcasts/Show", "mixed").await;
    let show = group_row(&ui, "Podcasts/Show").await;
    assert!(show.contains("1 of 2 episodes ticked"), "{show}");
    ui.close().await;
}

/// The rows at the top of the watch pane's section of `kind`.
async fn top_rows(ui: &Ui, kind: &str) -> i64 {
    ui.eval(&format!(
        "document.querySelectorAll('#watch details[data-kind=\"{kind}\"] .list > .row:not(.child)').length"
    ))
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_section_folds_by_its_rows_so_one_folder_of_40_files_is_open_as_one_row() {
    let ui = Ui::open(Setup {
        on_watch: (1..=40)
            .map(|n| (format!("Music/Long Album/{n:02}.mp3"), "untagged.mp3"))
            .collect(),
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "40 of about 500 audio files")
        .await;

    let open: bool = ui
        .eval("document.querySelector('#watch details[data-kind=\"music\"]').open")
        .await;
    assert!(open, "the music section is folded");
    assert_eq!(top_rows(&ui, "music").await, 1);
    let row = group_row(&ui, "Music/Long Album").await;
    assert!(row.contains("40 tracks"), "{row}");
    assert!(
        ui.text("#watch")
            .await
            .to_lowercase()
            .contains("music · 40")
    );
    ui.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_full_watch_of_500_tracks_in_10_folders_shows_10_rows_and_opens_one_to_its_50() {
    let ui = Ui::open(Setup {
        on_watch: (1..=10)
            .flat_map(|a| {
                (1..=50).map(move |n| (format!("Music/Album {a:02}/{n:02}.mp3"), "untagged.mp3"))
            })
            .collect(),
        ..Setup::default()
    })
    .await;
    ui.wait_for_text("#watch", "500 of about 500 audio files")
        .await;
    ui.wait_until(
        "the music section shows 10 rows",
        "document.querySelectorAll('#watch details[data-kind=\"music\"][open] .list > .row').length === 10",
        Duration::from_secs(10),
    )
    .await;
    assert!(
        ui.text("#watch")
            .await
            .to_lowercase()
            .contains("music · 500")
    );

    ui.click(&group("open-watch-group", "Music/Album 03")).await;

    ui.wait_until(
        "the third album shows its 50 tracks",
        "document.querySelectorAll('#watch details[data-kind=\"music\"] .row.child [data-act=\"pick-watch\"]').length === 50",
        FIVE_SECONDS,
    )
    .await;
    assert_eq!(top_rows(&ui, "music").await, 10);
    assert!(has_pane_tick(&ui, "Music/Album 03/50.mp3").await);
    ui.close().await;
}
