//! `gmm`: the command line. All behaviour lives in the library crate.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use garmin_music_manager::App;
use garmin_music_manager::watch::Watch;
use garmin_music_manager::watch::mtp::MtpWatch;
use garmin_music_manager::watch::simulated::SimulatedWatch;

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
        /// Use a simulated watch kept in this folder instead of the Garmin
        /// watch on USB, for development and tests. Makes the folder if
        /// needed. Without it, the app looks for the watch plugged in over
        /// USB in MTP mode.
        #[arg(long, value_name = "FOLDER")]
        simulated_watch: Option<PathBuf>,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match cli.command {
        Command::Serve {
            config,
            simulated_watch,
        } => serve(config, simulated_watch).await,
    }
}

async fn serve(config: Option<PathBuf>, simulated_watch: Option<PathBuf>) -> ExitCode {
    let Some(config) = config.or_else(garmin_music_manager::config::default_path) else {
        garmin_music_manager::stderr_line(
            "gmm: no home folder is set. Name the config file with --config or GMM_CONFIG.",
        );
        return ExitCode::FAILURE;
    };
    let watch: Box<dyn Watch> = match simulated_watch {
        None => {
            garmin_music_manager::stderr_line(
                "gmm: looking for the Garmin watch on USB (MTP mode)",
            );
            Box::new(MtpWatch::new())
        }
        Some(folder) => match SimulatedWatch::new(&folder) {
            Ok(watch) => {
                garmin_music_manager::stderr_line(&format!(
                    "gmm: using a simulated watch in {}, not a real one",
                    folder.display()
                ));
                Box::new(watch)
            }
            Err(error) => {
                garmin_music_manager::stderr_line(&format!(
                    "gmm: cannot keep a simulated watch in {}: {error}",
                    folder.display()
                ));
                return ExitCode::FAILURE;
            }
        },
    };
    let app = match App::from_config_file(&config, watch) {
        Ok(app) => app,
        Err(error) => {
            garmin_music_manager::stderr_line(&format!("gmm: {error}"));
            return ExitCode::FAILURE;
        }
    };
    if let Some(note) = app.config_note() {
        garmin_music_manager::stderr_line(&format!("gmm: {note}"));
    }
    let server = match app.bind().await {
        Ok(server) => server,
        Err(error) => {
            garmin_music_manager::stderr_line(&format!(
                "gmm: cannot listen on {}: {error}",
                app.listen_address()
            ));
            return ExitCode::FAILURE;
        }
    };
    garmin_music_manager::stderr_line(&format!(
        "gmm: serving on http://{}/",
        server.local_address()
    ));
    match server.run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            garmin_music_manager::stderr_line(&format!("gmm: the server stopped: {error}"));
            ExitCode::FAILURE
        }
    }
}
