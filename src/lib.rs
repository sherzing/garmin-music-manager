//! garmin-music-manager: see what audio is on the watch, browse the library,
//! and copy picked items to the watch.

mod api;
pub mod config;
pub mod config_writer;
pub mod convert;
pub mod copy;
mod copy_api;
pub mod desktop;
mod folders;
mod guard;
pub mod library;
mod listing;
mod log;
mod on_watch;
pub mod remove;
mod remove_api;
mod scanner;
pub mod store;
pub mod watch;

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Router;

use crate::api::{AppState, InUse, InUseNow};
use crate::config::{Config, ConfigError, LoadedConfig};
use crate::guard::Guard;
use crate::scanner::Scanner;
use crate::store::Store;
use crate::watch::keeper::Keeper;
use crate::watch::{Watch, WatchTiming};

pub use crate::log::{Log, stderr_line};

/// The folders of this computer the app uses outside the library.
#[derive(Clone, Debug)]
pub struct Places {
    /// The home folder, for a leading `~` in a library folder.
    pub home: Option<PathBuf>,
    /// The user's cache folder (`$XDG_CACHE_HOME`, else `~/.cache`). The
    /// library index lives in `garmin-music-manager/` below it.
    pub cache_home: Option<PathBuf>,
    /// The folder the copy makes its temp files in (converted files, and
    /// copies that get the kind tag). Each is removed after its send.
    pub temp_folder: PathBuf,
}

impl Places {
    /// From `HOME` and `XDG_CACHE_HOME`, the same way on Linux and macOS.
    pub fn from_environment() -> Places {
        let absolute = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        let home = absolute("HOME");
        let cache_home =
            absolute("XDG_CACHE_HOME").or_else(|| home.as_ref().map(|h| h.join(".cache")));
        Places {
            home,
            cache_home,
            temp_folder: std::env::temp_dir().join("garmin-music-manager"),
        }
    }

    /// `~/.config/garmin-music-manager`, where the dotfile lives: the
    /// fallback place for the state file.
    fn config_folder(&self) -> Option<PathBuf> {
        self.home
            .as_ref()
            .map(|h| h.join(".config").join("garmin-music-manager"))
    }

    fn cache_folder(&self) -> Option<PathBuf> {
        self.cache_home
            .as_ref()
            .map(|c| c.join("garmin-music-manager"))
    }
}

/// The app, built from a config file plus a watch implementation.
pub struct App {
    state: Arc<AppState>,
    guard: Arc<Guard>,
    listen: SocketAddr,
}

#[derive(Debug)]
pub enum StartError {
    Config(ConfigError),
    /// `[server] address` is not an IP address.
    BadAddress(String),
    /// `[server] address` would listen on every network (spec P3).
    WildcardAddress(String),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::Config(e) => write!(f, "{e}"),
            StartError::BadAddress(address) => write!(
                f,
                "[server] address {address:?} is not an IP address. Use 127.0.0.1 for this computer only."
            ),
            StartError::WildcardAddress(address) => write!(
                f,
                "[server] address {address} would listen on every network, so it is refused. \
                 Name one specific address instead: 127.0.0.1 for this computer only, \
                 or this computer's address on your private network."
            ),
        }
    }
}

impl std::error::Error for StartError {}

impl App {
    /// Starts the app from a config file, with the home and cache folders
    /// from the environment. The library scan starts in the background.
    pub fn from_config_file(path: &Path, watch: impl Watch) -> Result<App, StartError> {
        App::with_places(path, watch, Places::from_environment())
    }

    /// Like [`App::from_config_file`], with the home and cache folders given.
    pub fn with_places(path: &Path, watch: impl Watch, places: Places) -> Result<App, StartError> {
        App::with_timing(path, watch, places, WatchTiming::default())
    }

    /// Like [`App::with_places`], with how often to look for the watch and
    /// how long to wait for it given. The watch keeper starts in the
    /// background.
    pub fn with_timing(
        path: &Path,
        watch: impl Watch,
        places: Places,
        timing: WatchTiming,
    ) -> Result<App, StartError> {
        App::with_log(path, watch, places, timing, Log::stderr())
    }

    /// Like [`App::with_timing`], with the lines about the watch and about
    /// copies written to `log`.
    pub fn with_log(
        path: &Path,
        watch: impl Watch,
        places: Places,
        timing: WatchTiming,
        log: Log,
    ) -> Result<App, StartError> {
        let config = Config::load(path, places.home.as_deref()).map_err(StartError::Config)?;
        let server = &config.config.server;
        let address: IpAddr = server
            .address
            .parse()
            .map_err(|_| StartError::BadAddress(server.address.clone()))?;
        if address.is_unspecified() {
            return Err(StartError::WildcardAddress(server.address.clone()));
        }
        let listen = SocketAddr::new(address, server.port);
        let guard = Arc::new(Guard::new(address, &server.names));
        Ok(App::assemble(
            config,
            listen,
            guard,
            watch,
            places,
            timing,
            log,
            folders::Offer::No,
        ))
    }

    /// The app for the desktop app: like [`App::with_log`], but it listens
    /// on this computer only (127.0.0.1, port `port`), whatever the config
    /// names under `[server]`; that is for the terminal version (spec WA2).
    pub(crate) fn for_desktop(
        path: &Path,
        watch: impl Watch,
        places: Places,
        timing: WatchTiming,
        log: Log,
        port: u16,
        choose: Option<desktop::ChooseFolder>,
    ) -> Result<App, StartError> {
        let config = Config::load(path, places.home.as_deref()).map_err(StartError::Config)?;
        let address = IpAddr::from([127, 0, 0, 1]);
        let guard = Arc::new(Guard::new(address, &[]));
        let listen = SocketAddr::new(address, port);
        Ok(App::assemble(
            config,
            listen,
            guard,
            watch,
            places,
            timing,
            log,
            folders::Offer::Yes { choose },
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn assemble(
        config: LoadedConfig,
        listen: SocketAddr,
        guard: Arc<Guard>,
        watch: impl Watch,
        places: Places,
        timing: WatchTiming,
        log: Log,
        offer: folders::Offer,
    ) -> App {
        let in_use = InUseNow::new(in_use(config, &places));
        // Whenever the app takes hold of the watch, it first removes what a
        // copy cut off by an unplug left there, with the copy record of the
        // folders in use then.
        let cleaning = in_use.clone();
        let on_open = Box::new(move |session: &mut dyn crate::watch::Session| {
            let store = cleaning.get().store.clone();
            if let Err(error) = copy::clean_up(session, &store, &crate::watch::Stop::new()) {
                crate::log::stderr_line(&format!(
                    "gmm: cannot remove the part of a file an unplug left: {error}"
                ));
            }
        });
        let keeper = Keeper::start(Box::new(watch), timing, on_open, log.clone());
        let tools = copy::Tools {
            converter: convert::Converter::find(&in_use.get().config.config.convert),
            temp_folder: places.temp_folder.clone(),
            list_check: timing.list_check,
        };
        App {
            state: Arc::new(AppState {
                in_use,
                keeper,
                copier: Default::default(),
                remover: Default::default(),
                starting: Default::default(),
                tools,
                log,
                resume_within: timing.resume_within,
                places,
                offer,
            }),
            guard,
            listen,
        }
    }

    /// The listening state and the copy record.
    pub fn store(&self) -> Arc<Store> {
        self.state.in_use().store.clone()
    }

    /// The one address and port the server listens on.
    pub fn listen_address(&self) -> SocketAddr {
        self.listen
    }

    /// Binds the listen address. Port 0 picks a free port (used by tests).
    pub async fn bind(&self) -> std::io::Result<Server> {
        self.bind_on(self.listen, self.router()).await
    }

    /// Binds `address` instead of the listen address, to serve `router`.
    pub(crate) async fn bind_on(
        &self,
        address: SocketAddr,
        router: Router,
    ) -> std::io::Result<Server> {
        let listener = tokio::net::TcpListener::bind(address).await?;
        Ok(Server {
            listener,
            router,
            state: self.state.clone(),
        })
    }

    /// A line for the user about the config, such as where to create it.
    pub fn config_note(&self) -> Option<String> {
        self.state.in_use().config.note()
    }

    pub fn router(&self) -> Router {
        api::router(self.state.clone(), self.guard.clone())
    }
}

/// The config, scanner and store for the folders `config` names. The scan
/// starts in the background.
pub(crate) fn in_use(config: LoadedConfig, places: &Places) -> InUse {
    let store = Store::open(&config.config.library, places.config_folder().as_deref());
    let scanner = Scanner::start(config.config.library.clone(), places.cache_folder());
    InUse {
        config,
        scanner,
        store,
    }
}

/// A bound server, ready to run.
pub struct Server {
    listener: tokio::net::TcpListener,
    router: Router,
    state: Arc<AppState>,
}

impl Server {
    pub fn local_address(&self) -> SocketAddr {
        self.listener
            .local_addr()
            .expect("a bound listener has an address")
    }

    /// Serves until Ctrl-C or SIGTERM.
    pub async fn run(self) -> std::io::Result<()> {
        self.run_until(shutdown_signal()).await
    }

    /// Serves until `stop` is done, then lets go of the watch (spec WA6):
    /// the session is closed and the watch keeper has ended when this
    /// returns, unless the watch did not answer within a few seconds.
    pub async fn run_until(
        self,
        stop: impl std::future::Future<Output = ()> + Send + 'static,
    ) -> std::io::Result<()> {
        let served = axum::serve(self.listener, self.router)
            .with_graceful_shutdown(stop)
            .await;
        let state = self.state;
        let _ = tokio::task::spawn_blocking(move || let_go_of_the_watch(&state)).await;
        served
    }
}

/// Stops a running copy or removal the way an unplug would, then closes
/// the watch session and ends the watch keeper. Logs when the watch did not
/// let itself be closed in time.
fn let_go_of_the_watch(state: &AppState) {
    state.copier.halt();
    state.remover.halt();
    if !state.keeper.let_go() {
        state
            .log
            .line("gmm: the watch did not answer while letting go of it");
    }
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("can listen for SIGTERM");
        tokio::select! {
            _ = ctrl_c => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = ctrl_c.await;
    }
}
