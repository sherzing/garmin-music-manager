//! The desktop app without its window: what the window program (`desktop/`,
//! the program `wristband`) asks the core. Everything that can be decided
//! without a window lives here, so the window code stays thin.

use std::fs::{File, TryLockError};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::StatusCode;
use axum::routing::post;

use crate::api::AppState;
use crate::config::{Config, ServerConfig};
use crate::guard::{self, Guard};
use crate::watch::{Watch, WatchTiming};
use crate::{App, Log, Places};

/// The port the desktop app prefers.
pub const PORT: u16 = 8377;

/// How the desktop app starts.
pub struct Options {
    /// The port to listen on when it is free; else any free port.
    pub port: u16,
    pub places: Places,
    pub timing: WatchTiming,
    pub log: Log,
}

impl Default for Options {
    /// Port 8377, the folders from the environment, the usual looks at the
    /// watch, and the log on stderr.
    fn default() -> Options {
        Options {
            port: PORT,
            places: Places::from_environment(),
            timing: WatchTiming::default(),
            log: Log::stderr(),
        }
    }
}

/// What the window program is told while the app runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Another start of the app asked this one to show itself.
    ToTheFront,
    /// The page moved to this URL: load it.
    PageMoved(String),
}

/// What a start gave.
#[derive(Debug)]
pub enum Opened {
    /// The core runs in this program: open the window on [`Desktop::url`].
    Started(Box<Desktop>),
    /// The terminal version already runs on this computer: show its page
    /// at `url` instead. Closing the window leaves it running. Keep
    /// `standby` for as long as the window is open.
    Attached { url: String, standby: Standby },
    /// The terminal version already runs, listening beyond this computer
    /// at `url`: no second core is started. Tell the user to stop it, or
    /// to use it in a browser.
    TerminalOnNetwork { url: String },
    /// The app is open already: it was asked to come to the front.
    AlreadyOpen,
}

/// What the window program keeps while its window shows the terminal
/// version: the app's lock, and an ear for a second start's "come to the
/// front" (spec WA3). Dropping it gives up both.
#[derive(Debug)]
pub struct Standby {
    /// Runs the small server that hears "come to the front"; dropping it
    /// ends that. `None` when the server could not start.
    _listening: Option<tokio::runtime::Runtime>,
    _lock: Option<File>,
}

impl Standby {
    fn start(lock: Option<File>, events: Events) -> Standby {
        Standby {
            _listening: lock
                .as_ref()
                .and_then(|lock| listen_for_the_front(lock, events)),
            _lock: lock,
        }
    }
}

/// Serves "come to the front" alone, on a free port of this computer, and
/// notes its URL in the lock file for a second start to find. `None` when
/// that cannot be done; a second start then finds nobody to ask.
fn listen_for_the_front(lock: &File, events: Events) -> Option<tokio::runtime::Runtime> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .ok()?;
    let this_computer = IpAddr::from([127, 0, 0, 1]);
    let listener = runtime
        .block_on(tokio::net::TcpListener::bind(SocketAddr::new(
            this_computer,
            0,
        )))
        .ok()?;
    let port = listener.local_addr().ok()?.port();
    let router = window_routes(events, Arc::new(Guard::new(this_computer, &[])));
    runtime.spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    note_the_url(lock, &url_for(port));
    Some(runtime)
}

/// Whether the app may quit now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MayQuit {
    /// Nothing runs: quit at once.
    Yes,
    /// A job runs: ask the user this first.
    Ask(String),
}

/// The desktop app's core, running. Dropping it quits the app, as
/// [`Desktop::quit`] does; never drop it from inside an async task.
pub struct Desktop {
    runtime: tokio::runtime::Runtime,
    /// The core now; `None` after a restart that failed.
    core: Option<Core>,
    /// Where the core listens, or last listened.
    address: SocketAddr,
    /// The lock file, locked while this app runs (spec WA3); `None` where
    /// the system cannot lock it.
    lock: Option<File>,
    /// What a restart needs.
    config: PathBuf,
    watch: Box<dyn Fn() -> Box<dyn Watch> + Send + Sync>,
    options: Options,
    events: Events,
}

impl std::fmt::Debug for Desktop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Desktop")
            .field("address", &self.address)
            .finish()
    }
}

/// One run of the core: the app and its server.
struct Core {
    address: SocketAddr,
    state: Arc<AppState>,
    /// Ends the server.
    stop: tokio::sync::oneshot::Sender<()>,
    /// The server, until it has ended and let go of the watch.
    serving: tokio::task::JoinHandle<()>,
}

impl Desktop {
    /// The page's address, `http://localhost:<port>/`: the name, not the
    /// number, as macOS lets an app reach `localhost` in the clear but not
    /// an IP address.
    pub fn url(&self) -> String {
        url_for(self.listen_address().port())
    }

    /// Where the core listens: always on this computer only.
    pub fn listen_address(&self) -> SocketAddr {
        self.address
    }

    /// Whether the app may quit now, or what to ask the user first.
    pub fn may_quit(&self) -> MayQuit {
        let Some(core) = &self.core else {
            return MayQuit::Yes;
        };
        if core.state.copier.is_running() {
            MayQuit::Ask("A copy is running. Quit and stop it?".to_string())
        } else if core.state.remover.is_running() {
            MayQuit::Ask("A removal is running. Quit and stop it?".to_string())
        } else {
            MayQuit::Yes
        }
    }

    /// Stops the core and starts a fresh one from the config file, on the
    /// same port when it is free. The window is told the page's URL with
    /// [`Event::PageMoved`]. A running job is stopped as by [`Desktop::quit`],
    /// so ask [`Desktop::may_quit`] first.
    ///
    /// When the fresh core cannot start, the error says why and the app
    /// has no core until a restart works; quit then.
    pub fn restart(&mut self) -> Result<(), String> {
        self.stop_core();
        let core = start_core(
            &self.runtime,
            &self.config,
            &self.watch,
            &self.options,
            &self.events,
            self.address.port(),
        )?;
        self.address = core.address;
        self.core = Some(core);
        let url = self.url();
        if let Some(lock) = &self.lock {
            note_the_url(lock, &url);
        }
        (self.events)(Event::PageMoved(url));
        Ok(())
    }

    /// Ends the app: the server ends and the watch is let go of before
    /// this returns.
    pub fn quit(self) {
        drop(self);
    }

    fn stop_core(&mut self) {
        if let Some(core) = self.core.take() {
            let _ = core.stop.send(());
            let _ = self.runtime.block_on(core.serving);
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        self.stop_core();
    }
}

fn url_for(port: u16) -> String {
    format!("http://localhost:{port}/")
}

/// Starts the desktop app for the config file at `config`.
pub fn open(
    config: &Path,
    watch: impl Fn() -> Box<dyn Watch> + Send + Sync + 'static,
    options: Options,
    events: impl Fn(Event) + Send + Sync + 'static,
) -> Result<Opened, String> {
    let lock = match take_the_lock(config) {
        Lock::Ours(lock) => lock,
        Lock::Theirs(path) => {
            bring_to_the_front(&path);
            return Ok(Opened::AlreadyOpen);
        }
    };
    let loaded = Config::load(config, options.places.home.as_deref()).map_err(|e| e.to_string())?;
    let events: Events = Arc::new(events);
    if let Some(address) = terminal_address(&loaded.config.server)
        && answers_as_this_app(address)
    {
        return Ok(if address.ip().is_loopback() {
            Opened::Attached {
                url: url_for(address.port()),
                standby: Standby::start(lock, events),
            }
        } else {
            Opened::TerminalOnNetwork {
                url: format!("http://{address}/"),
            }
        });
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|error| format!("cannot start: {error}"))?;
    let core = start_core(&runtime, config, &watch, &options, &events, options.port)?;
    if let Some(lock) = &lock {
        note_the_url(lock, &url_for(core.address.port()));
    }
    Ok(Opened::Started(Box::new(Desktop {
        runtime,
        address: core.address,
        core: Some(core),
        lock,
        config: config.to_path_buf(),
        watch: Box::new(watch),
        options,
        events,
    })))
}

/// Builds the app from the config file and serves it on 127.0.0.1, port
/// `port` when it is free, else any free port.
fn start_core(
    runtime: &tokio::runtime::Runtime,
    config: &Path,
    watch: &dyn Fn() -> Box<dyn Watch>,
    options: &Options,
    events: &Events,
    port: u16,
) -> Result<Core, String> {
    let app = App::for_desktop(
        config,
        watch(),
        options.places.clone(),
        options.timing,
        options.log.clone(),
        port,
    )
    .map_err(|error| error.to_string())?;
    let preferred = app.listen_address();
    let router = app
        .router()
        .merge(window_routes(events.clone(), app.guard.clone()));
    let server = runtime
        .block_on(async {
            match app.bind_on(preferred, router.clone()).await {
                Ok(server) => Ok(server),
                Err(_) => {
                    app.bind_on(SocketAddr::new(preferred.ip(), 0), router)
                        .await
                }
            }
        })
        .map_err(|error| format!("cannot listen on this computer: {error}"))?;
    let address = server.local_address();
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = runtime.spawn(async move {
        let stopped = async move {
            let _ = stopped.await;
        };
        if let Err(error) = server.run_until(stopped).await {
            crate::log::stderr_line(&format!("wristband: the server stopped: {error}"));
        }
    });
    Ok(Core {
        address,
        state: app.state.clone(),
        stop,
        serving,
    })
}

/// How the window program hears of events.
type Events = Arc<dyn Fn(Event) + Send + Sync>;

/// The routes only the desktop app has, behind the same guard as the rest:
/// `POST /api/window/front` asks the window to come to the front (sent by
/// a second start, spec WA3).
fn window_routes(events: Events, guard: Arc<Guard>) -> Router {
    Router::new()
        .route(
            "/api/window/front",
            post(move || async move {
                events(Event::ToTheFront);
                StatusCode::NO_CONTENT
            }),
        )
        .layer(axum::middleware::from_fn_with_state(guard, guard::check))
}

/// Whose the lock file is.
enum Lock {
    /// This start's: it runs the app. `None` when the system cannot lock
    /// the file; then there is no guard against a second app.
    Ours(Option<File>),
    /// Another app's, still running: the lock file at this path holds its
    /// URL.
    Theirs(PathBuf),
}

/// The lock file of the desktop app for the config file at `config`:
/// beside it, named after it.
fn lock_path(config: &Path) -> PathBuf {
    let mut name = config
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(".lock");
    config.with_file_name(name)
}

/// Takes the lock file, unless another app holds it. A lock left by a
/// program that ended without letting go is free again: the system drops
/// a lock with the process that held it.
fn take_the_lock(config: &Path) -> Lock {
    let path = lock_path(config);
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let file = match File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) => {
            crate::log::stderr_line(&format!(
                "wristband: cannot open the lock file {}: {error}",
                path.display()
            ));
            return Lock::Ours(None);
        }
    };
    match file.try_lock() {
        Ok(()) => Lock::Ours(Some(file)),
        Err(TryLockError::WouldBlock) => Lock::Theirs(path),
        Err(TryLockError::Error(error)) => {
            crate::log::stderr_line(&format!(
                "wristband: cannot lock {}: {error}",
                path.display()
            ));
            Lock::Ours(None)
        }
    }
}

/// Writes the app's URL into its lock file, for a second start to find.
fn note_the_url(mut lock: &File, url: &str) {
    let _ = lock.set_len(0);
    let _ = lock.seek(SeekFrom::Start(0));
    let _ = lock.write_all(url.as_bytes());
}

/// How long a second start waits for the first to note its URL.
const URL_WITHIN: Duration = Duration::from_secs(5);

/// Asks the app whose lock file is at `path` to come to the front. It may
/// be starting still: then its URL is not in the file yet.
fn bring_to_the_front(path: &Path) {
    let start = std::time::Instant::now();
    loop {
        let port = std::fs::read_to_string(path).ok().and_then(|url| {
            url.trim()
                .strip_prefix("http://localhost:")?
                .strip_suffix('/')?
                .parse::<u16>()
                .ok()
        });
        if let Some(port) = port {
            let address = SocketAddr::from(([127, 0, 0, 1], port));
            let host = format!("localhost:{port}");
            if let Some((204, _)) = ask(address, "POST", &host, "/api/window/front") {
                return;
            }
        }
        if start.elapsed() >= URL_WITHIN {
            crate::log::stderr_line("wristband: the app that is open did not answer");
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Where the terminal version would listen with this config, when it can
/// listen there at all.
fn terminal_address(server: &ServerConfig) -> Option<SocketAddr> {
    let ip: IpAddr = server.address.parse().ok()?;
    (!ip.is_unspecified() && server.port != 0).then(|| SocketAddr::new(ip, server.port))
}

/// How long to wait for a program at a port to answer a short question.
const CONNECT_WITHIN: Duration = Duration::from_millis(500);
const ANSWER_WITHIN: Duration = Duration::from_secs(2);

/// Whether this app (its terminal version) answers at `address`: its
/// `GET /api/status` has the app's version, page build and watch.
fn answers_as_this_app(address: SocketAddr) -> bool {
    let Some((200, body)) = ask(address, "GET", &address.to_string(), "/api/status") else {
        return false;
    };
    serde_json::from_str::<serde_json::Value>(&body).is_ok_and(|status| {
        status["version"].is_string() && status["build"].is_string() && status["watch"].is_object()
    })
}

/// A tiny HTTP/1.1 request to `address` with Host `host` and, for a POST,
/// an empty JSON body. Gives the status code and the body; `None` when
/// nothing answered in time. The core needs no HTTP client for this.
fn ask(address: SocketAddr, method: &str, host: &str, path: &str) -> Option<(u16, String)> {
    let mut stream = TcpStream::connect_timeout(&address, CONNECT_WITHIN).ok()?;
    stream.set_read_timeout(Some(ANSWER_WITHIN)).ok()?;
    stream.set_write_timeout(Some(ANSWER_WITHIN)).ok()?;
    let body = if method == "GET" { "" } else { "{}" };
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).ok()?;
    let mut response = Vec::new();
    stream.take(1024 * 1024).read_to_end(&mut response).ok()?;
    let response = String::from_utf8_lossy(&response);
    let (head, body) = response.split_once("\r\n\r\n")?;
    let status = head.split(' ').nth(1)?.parse().ok()?;
    Some((status, body.to_string()))
}
