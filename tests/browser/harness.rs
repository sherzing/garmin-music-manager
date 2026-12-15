//! The browser seam: the real program, started in this process over a
//! fixture library and a simulated watch whose switches the test holds, and
//! a real headless Chromium pointed at it. Each test gets its own app, its
//! own browser and its own page.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chromiumoxide::cdp::browser_protocol::input::{DispatchKeyEventParams, DispatchKeyEventType};
use chromiumoxide::handler::viewport::Viewport;
use chromiumoxide::{Browser, BrowserConfig, Page};
use futures_util::StreamExt;
use garmin_music_manager::App;
use garmin_music_manager::desktop::{self, ChooseFolder, Desktop};
use garmin_music_manager::watch::Watch;
use garmin_music_manager::watch::simulated::SimulatedWatch;

use crate::common;

/// The environment variable that names the browser to use.
pub const BROWSER_VARIABLE: &str = "GMM_CHROME";

/// How often starting the browser is tried before a test fails with "cannot
/// start the browser".
const BROWSER_STARTS: u32 = 3;

/// The Chromium or Chrome to drive: `GMM_CHROME` first, then the usual
/// places on Linux and macOS. Panics, naming the variable, when there is
/// none: the browser tests fail, never skip, without a browser.
pub fn find_browser() -> PathBuf {
    if let Some(path) = std::env::var_os(BROWSER_VARIABLE) {
        let path = PathBuf::from(path);
        assert!(
            path.exists(),
            "{BROWSER_VARIABLE} names {}, which does not exist",
            path.display()
        );
        return path;
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    // A Chromium that Playwright downloaded, newest first.
    if let Some(home) = std::env::var_os("HOME") {
        for cache in [".cache/ms-playwright", "Library/Caches/ms-playwright"] {
            let mut found: Vec<PathBuf> = std::fs::read_dir(Path::new(&home).join(cache))
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("chromium-"))
                })
                .collect();
            found.sort();
            for folder in found.into_iter().rev() {
                candidates.push(folder.join("chrome-linux64/chrome"));
                candidates.push(folder.join("chrome-linux/chrome"));
                candidates.push(folder.join("chrome-mac/Chromium.app/Contents/MacOS/Chromium"));
                candidates
                    .push(folder.join("chrome-mac-arm64/Chromium.app/Contents/MacOS/Chromium"));
            }
        }
    }
    candidates.push("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into());
    candidates.push("/Applications/Chromium.app/Contents/MacOS/Chromium".into());
    if let Some(path) = std::env::var_os("PATH") {
        for folder in std::env::split_paths(&path) {
            for name in [
                "google-chrome",
                "google-chrome-stable",
                "chromium",
                "chromium-browser",
            ] {
                candidates.push(folder.join(name));
            }
        }
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .unwrap_or_else(|| {
            panic!(
                "the browser tests need Chromium or Google Chrome, and none was found. \
                 Install one, or name it with {BROWSER_VARIABLE}=<path to the browser program>"
            )
        })
}

/// Writes the dotfile's text, given the test's temp folder.
pub type MakeConfig = Box<dyn FnOnce(&Path) -> String>;

/// Sets the simulated watch's switches before the app starts.
pub type Prepare = Box<dyn FnOnce(&SimulatedWatch)>;

/// What a test starts with.
pub struct Setup {
    /// The dotfile's text, given the test's temp folder; `None` writes no
    /// dotfile at all.
    pub config: Option<MakeConfig>,
    /// Whether the simulated watch is plugged in at the start.
    pub plugged_in: bool,
    /// Audio files on the watch at the start, put there by "another tool":
    /// (path on the watch, fixture name).
    pub on_watch: Vec<(String, &'static str)>,
    /// The watch's size in bytes.
    pub capacity: u64,
    /// Sets the watch's switches before the app starts.
    pub prepare: Option<Prepare>,
    /// How long the app waits calmly for a watch not offering its music
    /// storage before it says what to do; none by default.
    pub not_offering_grace: Duration,
    /// How long a copy the connection broke waits for the watch; the fast
    /// timing's by default.
    pub resume_within: Option<Duration>,
    pub width: u32,
    pub height: u32,
    /// Which program serves the page: the terminal version by default.
    pub program: Program,
}

/// The program a test starts.
#[derive(Default)]
pub enum Program {
    /// `gmm serve`: the folders are in the config file only.
    #[default]
    Terminal,
    /// The desktop app's core (`desktop::open`), without its window, on a
    /// free port of this computer. `choose_folder` stands in for the
    /// system's folder dialog; `None` is a system without one. It never
    /// looks for a terminal version to show instead.
    Desktop { choose_folder: Option<ChooseFolder> },
}

impl Program {
    /// The desktop app with `choose` as its folder dialog.
    pub fn desktop(choose: Option<ChooseFolder>) -> Program {
        Program::Desktop {
            choose_folder: choose,
        }
    }
}

impl Default for Setup {
    /// The filter library (see `common::filter_library`), a watch that is
    /// plugged in and holds the album's first track, the tagged episode and
    /// a file that is not in the library, in a 1440x900 window.
    fn default() -> Setup {
        Setup {
            config: Some(Box::new(common::filter_library)),
            plugged_in: true,
            on_watch: vec![
                ("Music/Band/First Light/morning.mp3".into(), "morning.mp3"),
                ("Music/Other/mixtape.ogg".into(), "untagged.ogg"),
                ("Podcasts/Show/episode.mp3".into(), "episode.mp3"),
            ],
            capacity: 32_000_000_000,
            prepare: None,
            not_offering_grace: Duration::ZERO,
            resume_within: None,
            width: 1440,
            height: 900,
            program: Program::Terminal,
        }
    }
}

/// The app and the browser page on it.
pub struct Ui {
    pub page: Page,
    pub watch: SimulatedWatch,
    /// The app's listening state and copy record (the terminal version's
    /// only).
    pub store: Held,
    pub dir: tempfile::TempDir,
    browser: Browser,
    browser_events: tokio::task::JoinHandle<()>,
    /// The terminal version's HTTP server; `None` for the desktop app.
    server: Option<tokio::task::JoinHandle<()>>,
    /// The desktop app's core; quits when dropped.
    desktop: Quitting,
    /// Once set, the status names another build than the page's.
    updated: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Given back last, once the browser is gone.
    _slot: Slot,
}

/// A place among the browsers that may run at the same time. The tests run
/// side by side, each with its own browser; without a limit a small machine
/// starts dozens of browsers at once and the waits run out.
struct Slot;

static FREE_SLOTS: std::sync::LazyLock<(std::sync::Mutex<usize>, std::sync::Condvar)> =
    std::sync::LazyLock::new(|| {
        // Half the processors, but at least 2 and at most 8.
        let processors = std::thread::available_parallelism().map_or(2, |n| n.get());
        let slots = (processors / 2).clamp(2, 8);
        (std::sync::Mutex::new(slots), std::sync::Condvar::new())
    });

impl Slot {
    /// Waits for a free place and takes it.
    fn take() -> Slot {
        let (free, freed) = &*FREE_SLOTS;
        let mut free = free.lock().unwrap_or_else(|e| e.into_inner());
        while *free == 0 {
            free = freed.wait(free).unwrap_or_else(|e| e.into_inner());
        }
        *free -= 1;
        Slot
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let (free, freed) = &*FREE_SLOTS;
        *free.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        freed.notify_one();
    }
}

/// The terminal version's store: the desktop app's core does not hand its
/// own out, so a flow on the desktop app that reaches for it fails.
pub struct Held(Option<std::sync::Arc<garmin_music_manager::store::Store>>);

impl std::ops::Deref for Held {
    type Target = garmin_music_manager::store::Store;

    fn deref(&self) -> &Self::Target {
        self.0
            .as_deref()
            .expect("the desktop app's store is not reachable from a test")
    }
}

/// The desktop app's core, quit on a thread of its own when dropped:
/// quitting blocks on the core's own runtime, which must never happen
/// inside an async task (also when a flow fails and the `Ui` is dropped).
struct Quitting(Option<Desktop>);

impl Quitting {
    fn quit(&mut self) {
        if let Some(desktop) = self.0.take() {
            let quit = std::thread::spawn(move || desktop.quit());
            let _ = quit.join();
        }
    }
}

impl Drop for Quitting {
    fn drop(&mut self) {
        self.quit();
    }
}

/// A port no program listens on now.
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Collects errors the page throws or logs, so a test can say there were
/// none.
const ERROR_TRAP: &str = r#"
window.__errors = [];
window.addEventListener('error', e => window.__errors.push(String(e.message)));
window.addEventListener('unhandledrejection', e => window.__errors.push('rejected: ' + String(e.reason)));
const __consoleError = console.error;
console.error = (...a) => { window.__errors.push(a.map(String).join(' ')); __consoleError(...a); };
"#;

impl Ui {
    /// Starts the app and a browser, and opens the page.
    pub async fn open(setup: Setup) -> Ui {
        let slot = tokio::task::block_in_place(Slot::take);
        let dir = tempfile::tempdir().unwrap();
        let config_path = dir.path().join("config.toml");
        // The app listens on a free port of this computer only.
        if let Some(make) = setup.config {
            let config = make(dir.path());
            let config = format!("{config}\n[server]\naddress = \"127.0.0.1\"\nport = 0\n");
            std::fs::write(&config_path, config).unwrap();
        }
        let watch =
            SimulatedWatch::with_capacity(&dir.path().join("watch"), setup.capacity).unwrap();
        for (path, fixture) in &setup.on_watch {
            common::put(watch.folder(), path, fixture);
        }
        if !setup.plugged_in {
            watch.unplug();
        }
        if let Some(prepare) = setup.prepare {
            prepare(&watch);
        }
        let timing = garmin_music_manager::watch::WatchTiming {
            not_offering_grace: setup.not_offering_grace,
            resume_within: setup
                .resume_within
                .unwrap_or(common::fast_watch_timing().resume_within),
            ..common::fast_watch_timing()
        };
        let updated = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (url, store, server, desktop) = match setup.program {
            Program::Terminal => {
                let app = App::with_timing(
                    &config_path,
                    watch.clone(),
                    common::places(dir.path()),
                    timing,
                )
                .unwrap();
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let address = listener.local_addr().unwrap();
                let router = app.router().layer(axum::middleware::from_fn_with_state(
                    updated.clone(),
                    another_build_once_updated,
                ));
                let store = app.store();
                let server = tokio::spawn(async move {
                    axum::serve(listener, router).await.unwrap();
                });
                (
                    format!("http://{address}/"),
                    Some(store),
                    Some(server),
                    None,
                )
            }
            Program::Desktop { choose_folder } => {
                let desktop = open_desktop(&config_path, &watch, dir.path(), timing, choose_folder);
                (desktop.url(), None, None, Some(desktop))
            }
        };
        let desktop = Quitting(desktop);

        // Starting can fail without any fault of ours: on macOS, Chrome starts from a
        // clone of its own program folder, and several Chromes starting at once can clear
        // away each other's clone ("Library not loaded ... code_sign_clone"). So the
        // start, and only the start, is tried up to three times, each with its own
        // profile folder.
        let mut tries = 0;
        let (browser, mut handler) = loop {
            tries += 1;
            let config = BrowserConfig::builder()
                .chrome_executable(find_browser())
                .new_headless_mode()
                // The tests only ever open our own local page; on some Linux
                // set-ups (AppArmor) Chromium's sandbox cannot start at all.
                .no_sandbox()
                .user_data_dir(dir.path().join(format!("browser-{tries}")))
                .window_size(setup.width, setup.height)
                .viewport(Viewport {
                    width: setup.width,
                    height: setup.height,
                    device_scale_factor: Some(1.0),
                    emulating_mobile: false,
                    is_landscape: setup.width > setup.height,
                    has_touch: false,
                })
                .launch_timeout(Duration::from_secs(30))
                .build()
                .unwrap();
            match Browser::launch(config).await {
                Ok(started) => break started,
                Err(e) if tries < BROWSER_STARTS => {
                    eprintln!("the browser did not start (try {tries} of {BROWSER_STARTS}): {e}");
                    tokio::time::sleep(Duration::from_millis(500 * u64::from(tries))).await;
                }
                Err(e) => panic!("cannot start the browser: {e}"),
            }
        };
        let browser_events = tokio::spawn(async move { while handler.next().await.is_some() {} });
        let page = browser.new_page("about:blank").await.unwrap();
        page.add_init_script(ERROR_TRAP).await.unwrap();
        page.goto(url).await.unwrap();
        Ui {
            page,
            watch,
            store: Held(store),
            dir,
            browser,
            browser_events,
            server,
            desktop,
            updated,
            _slot: slot,
        }
    }

    /// The value of a JavaScript expression on the page.
    pub async fn eval<T: serde::de::DeserializeOwned>(&self, expression: &str) -> T {
        self.page
            .evaluate(expression)
            .await
            .unwrap_or_else(|e| panic!("cannot evaluate {expression}: {e}"))
            .into_value()
            .unwrap_or_else(|e| panic!("{expression} gave an unexpected value: {e}"))
    }

    /// The visible text of the first element `selector` names, or "" when
    /// there is none.
    pub async fn text(&self, selector: &str) -> String {
        self.eval(&format!(
            "(document.querySelector({}) || {{innerText: ''}}).innerText",
            js_string(selector)
        ))
        .await
    }

    /// Waits until the JavaScript condition `condition` holds, checking
    /// every 50 ms, for at most `limit`. Panics naming `what` and showing
    /// the page's text when it does not.
    pub async fn wait_until(&self, what: &str, condition: &str, limit: Duration) {
        let started = Instant::now();
        loop {
            let holds: bool = self
                .page
                .evaluate(format!("!!({condition})"))
                .await
                .ok()
                .and_then(|r| r.into_value().ok())
                .unwrap_or(false);
            if holds {
                return;
            }
            if started.elapsed() > limit {
                let text = self.text("body").await;
                panic!("not within {limit:?}: {what}\n--- the page says:\n{text}");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Waits up to 10 s until the text of `selector` contains `text`.
    pub async fn wait_for_text(&self, selector: &str, text: &str) {
        self.wait_until(
            &format!("{selector} shows {text:?}"),
            &format!(
                "(document.querySelector({}) || {{innerText: ''}}).innerText.includes({})",
                js_string(selector),
                js_string(text)
            ),
            Duration::from_secs(10),
        )
        .await;
    }

    /// Clicks the first element `selector` names, as a mouse would. The page
    /// may redraw between finding the element and clicking it (seen on
    /// macOS); then the element is found again, for up to 5 s.
    pub async fn click(&self, selector: &str) {
        let mut last = String::new();
        for _ in 0..50 {
            match self.try_click(selector).await {
                Ok(()) => return,
                Err(e) => last = e,
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("no {selector} to click: {last}");
    }

    async fn try_click(&self, selector: &str) -> Result<(), String> {
        let element = self
            .page
            .find_element(selector)
            .await
            .map_err(|e| e.to_string())?;
        element.click().await.map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Clicks the button whose text is `text` inside `scope`. A redraw
    /// replaces the button, so the button is looked up again before each try.
    pub async fn click_button(&self, scope: &str, text: &str) {
        let mark = format!(
            "(() => {{ const b = [...document.querySelectorAll({} + ' button')]
                 .find(b => b.innerText.trim() === {});
               if (!b) return false; b.setAttribute('data-test-click', '1'); return true; }})()",
            js_string(scope),
            js_string(text)
        );
        let mut last = String::from("there is no such button");
        for _ in 0..50 {
            let found: bool = self.eval(&mark).await;
            if found {
                match self.try_click("[data-test-click]").await {
                    Ok(()) => {
                        let _: bool = self
                            .eval("(() => { document.querySelectorAll('[data-test-click]').forEach(b => b.removeAttribute('data-test-click')); return true; })()")
                            .await;
                        return;
                    }
                    Err(e) => last = e,
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("no button {text:?} in {scope} to click: {last}");
    }

    /// Types `text` into the page as a keyboard would, into what has focus.
    pub async fn type_text(&self, text: &str) {
        for c in text.chars() {
            self.key(&c.to_string(), Some(&c.to_string())).await;
        }
    }

    /// Presses one key, such as "Escape" or "/", on what has focus.
    pub async fn press(&self, key: &str) {
        let text = match key {
            // Enter types a carriage return, which is what activates a button.
            "Enter" => Some("\r"),
            _ => (key.chars().count() == 1).then_some(key),
        };
        self.key(key, text).await;
    }

    async fn key(&self, key: &str, text: Option<&str>) {
        let code = match key {
            "Escape" => Some(27),
            "Enter" => Some(13),
            "Tab" => Some(9),
            "Backspace" => Some(8),
            " " => Some(32),
            _ => None,
        };
        let mut down = DispatchKeyEventParams::builder()
            .r#type(if text.is_some() {
                DispatchKeyEventType::KeyDown
            } else {
                DispatchKeyEventType::RawKeyDown
            })
            .key(key);
        let mut up = DispatchKeyEventParams::builder()
            .r#type(DispatchKeyEventType::KeyUp)
            .key(key);
        if let Some(code) = code {
            down = down
                .windows_virtual_key_code(code)
                .native_virtual_key_code(code);
            up = up
                .windows_virtual_key_code(code)
                .native_virtual_key_code(code);
        }
        if let Some(text) = text {
            down = down.text(text);
        }
        self.page.execute(down.build().unwrap()).await.unwrap();
        self.page.execute(up.build().unwrap()).await.unwrap();
    }

    /// From now on the status names another build than the page's, as if
    /// the app had been replaced by a newer one while the page was open.
    /// Everything else passes through untouched.
    pub fn pretend_the_app_was_updated(&self) {
        assert!(self.server.is_some(), "only for the terminal version");
        self.updated
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Stops the app's HTTP server, as if the program had ended; the page
    /// stays open.
    pub fn stop_app(&self) {
        self.server
            .as_ref()
            .expect("only for the terminal version")
            .abort();
    }

    /// Loads the page again, as the reload button would.
    pub async fn reload(&self) {
        self.page.reload().await.unwrap();
    }

    /// Saves a PNG of the page as it is now.
    pub async fn screenshot(&self, path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let png = self
            .page
            .screenshot(
                chromiumoxide::page::ScreenshotParams::builder()
                    .format(
                        chromiumoxide::cdp::browser_protocol::page::CaptureScreenshotFormat::Png,
                    )
                    .build(),
            )
            .await
            .unwrap();
        std::fs::write(path, png).unwrap();
    }

    /// Closes the browser and the app, after checking the page threw and
    /// logged no errors.
    pub async fn close(mut self) {
        let errors: Vec<String> = self.eval("window.__errors || []").await;
        self.browser.close().await.ok();
        self.browser.wait().await.ok();
        self.browser_events.abort();
        if let Some(server) = &self.server {
            server.abort();
        }
        tokio::task::block_in_place(|| self.desktop.quit());
        assert!(errors.is_empty(), "the page had errors: {errors:?}");
    }
}

/// Starts the desktop app's core for the config file at `config`, with
/// home and cache folders in `dir` and `watch` as the watch. Off the async
/// worker threads: the core starts its own runtime.
fn open_desktop(
    config: &Path,
    watch: &SimulatedWatch,
    dir: &Path,
    timing: garmin_music_manager::watch::WatchTiming,
    choose_folder: Option<ChooseFolder>,
) -> Desktop {
    let watch = watch.clone();
    let options = desktop::Options {
        port: free_port(),
        places: common::places(dir),
        timing,
        log: garmin_music_manager::Log::stderr(),
        choose_folder,
        // A terminal version that happens to run on this computer must not
        // take the flow over.
        look_for_terminal_version: false,
    };
    let opened = tokio::task::block_in_place(|| {
        desktop::open(
            config,
            move || -> Box<dyn Watch> { Box::new(watch.clone()) },
            options,
            |_| {},
        )
    });
    match opened {
        Ok(desktop::Opened::Started(desktop)) => *desktop,
        Ok(other) => panic!("the desktop app did not start its core: {other:?}"),
        Err(error) => panic!("the desktop app did not start: {error}"),
    }
}

/// `text` as a JavaScript string literal.
pub fn js_string(text: &str) -> String {
    serde_json::to_string(text).unwrap()
}

/// The build the status names once the app is pretended to be updated.
pub const ANOTHER_BUILD: &str = "0123456789abcdef";

/// Passes every request through; once `updated` is set, swaps the `build`
/// in the answer of GET /api/status for [`ANOTHER_BUILD`].
async fn another_build_once_updated(
    axum::extract::State(updated): axum::extract::State<
        std::sync::Arc<std::sync::atomic::AtomicBool>,
    >,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let is_status = request.uri().path() == "/api/status";
    let response = next.run(request).await;
    if !is_status || !updated.load(std::sync::atomic::Ordering::SeqCst) {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let mut status: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    status["build"] = ANOTHER_BUILD.into();
    parts.headers.remove(axum::http::header::CONTENT_LENGTH);
    axum::response::Response::from_parts(parts, axum::body::Body::from(status.to_string()))
}
