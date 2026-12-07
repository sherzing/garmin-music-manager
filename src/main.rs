//! `gmm`: the command line. All behaviour lives in the library crate.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use garmin_music_manager::App;
use garmin_music_manager::watch::NoWatch;

#[derive(Parser)]
#[command(
    name = "gmm",
    version,
    about = "See what audio is on a Garmin watch and copy from your library to it."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Serve the web UI and the HTTP API.
    Serve {
        /// The config file [default: ~/.config/garmin-music-manager/config.toml]
        #[arg(long, env = "GMM_CONFIG")]
        config: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Serve { config } => serve(config).await,
    }
}

async fn serve(config: Option<PathBuf>) -> ExitCode {
    let Some(config) = config.or_else(garmin_music_manager::config::default_path) else {
        eprintln!("gmm: no home folder is set. Name the config file with --config or GMM_CONFIG.");
        return ExitCode::FAILURE;
    };
    let app = match App::from_config_file(&config, NoWatch) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("gmm: {error}");
            return ExitCode::FAILURE;
        }
    };
    if let Some(note) = app.config_note() {
        eprintln!("gmm: {note}");
    }
    let server = match app.bind().await {
        Ok(server) => server,
        Err(error) => {
            eprintln!("gmm: cannot listen on {}: {error}", app.listen_address());
            return ExitCode::FAILURE;
        }
    };
    eprintln!("gmm: serving on http://{}/", server.local_address());
    match server.run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("gmm: the server stopped: {error}");
            ExitCode::FAILURE
        }
    }
}
