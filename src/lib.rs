//! garmin-music-manager: see what audio is on the watch, browse the library,
//! and copy picked items to the watch.

mod api;
pub mod config;
pub mod library;
pub mod watch;

use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;

use axum::Router;

use crate::api::AppState;
use crate::config::{Config, ConfigError};
use crate::watch::Watch;

/// The app, built from a config file plus a watch implementation.
pub struct App {
    state: Arc<AppState>,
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
    pub fn from_config_file(path: &Path, _watch: impl Watch) -> Result<App, StartError> {
        let config = Config::load(path).map_err(StartError::Config)?;
        let server = &config.config.server;
        let address: IpAddr = server
            .address
            .parse()
            .map_err(|_| StartError::BadAddress(server.address.clone()))?;
        if address.is_unspecified() {
            return Err(StartError::WildcardAddress(server.address.clone()));
        }
        let listen = SocketAddr::new(address, server.port);
        Ok(App {
            state: Arc::new(AppState { config }),
            listen,
        })
    }

    /// The one address and port the server listens on.
    pub fn listen_address(&self) -> SocketAddr {
        self.listen
    }

    /// Binds the listen address. Port 0 picks a free port (used by tests).
    pub async fn bind(&self) -> std::io::Result<Server> {
        let listener = tokio::net::TcpListener::bind(self.listen).await?;
        Ok(Server {
            listener,
            router: self.router(),
        })
    }

    /// A line for the user about the config, such as where to create it.
    pub fn config_note(&self) -> Option<String> {
        self.state.config.note()
    }

    pub fn router(&self) -> Router {
        api::router(self.state.clone())
    }
}

/// A bound server, ready to run.
pub struct Server {
    listener: tokio::net::TcpListener,
    router: Router,
}

impl Server {
    pub fn local_address(&self) -> SocketAddr {
        self.listener
            .local_addr()
            .expect("a bound listener has an address")
    }

    /// Serves until Ctrl-C or SIGTERM.
    pub async fn run(self) -> std::io::Result<()> {
        axum::serve(self.listener, self.router)
            .with_graceful_shutdown(shutdown_signal())
            .await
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
