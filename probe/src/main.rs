//! gmm-probe: a throwaway probe that runs the real-watch checks from
//! docs/sdlc/01-copy-to-watch/research.md ("Needs the real device") over mtp-rs.
//! See probe/README.md for the order to run the commands in.

mod audio;
mod identify;
mod identity;
mod info;
mod look;
mod names;
mod playlist;
mod props;
mod snapshot;
mod stuck;
mod transfer;
mod watch;
mod writes;

use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "gmm-probe",
    about = "Probe a Garmin music watch over MTP (spike, throwaway)"
)]
struct Cli {
    /// Seconds mtp-rs waits on one USB transfer. A send may take this plus 1 s per 4 MiB to be answered.
    #[arg(long, global = true, default_value_t = 120)]
    timeout_secs: u64,
    /// Use a virtual watch (a folder on disk) instead of USB. Default folder: probe/out/virtual-watch.
    #[arg(long = "virtual", global = true)]
    virtual_watch: bool,
    /// Folder for the virtual watch (implies --virtual).
    #[arg(long, global = true)]
    virtual_dir: Option<PathBuf>,
    /// Do not let mtp-rs list folders with GetObjectPropList (use one GetObjectInfo per object).
    #[arg(long, global = true)]
    no_prop_list: bool,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// USB identity of vendor-091e devices, interface strings, and whether another program holds the watch.
    Identify,
    /// Model, firmware, operations, events, object properties per audio format (0xDC91?), storages.
    Info,
    /// Root listing, GARMIN/ names (one level), and every other folder in full with sizes and dates.
    Tree {
        /// Walk again with the GetObjectPropList listing path toggled and compare.
        #[arg(long)]
        compare: bool,
    },
    /// The media folders declared in GARMIN/GarminDevice.xml (nothing else from that file is shown).
    MediaFolders,
    /// Send one gmm-probe-* MP3, list it, compare size, read it back, time the watch's answer.
    WriteTest {
        /// Folder to send into (must exist; never created).
        #[arg(long, default_value = "Music")]
        folder: String,
        /// Send a file of about this many MiB instead of a 5 s tone (for check 14: try 100 and 1024).
        #[arg(long)]
        size_mb: Option<u64>,
    },
    /// Delete gmm-probe-* files (and, with --all-probe-files, gmm-probe-* folders with the files
    /// in them). Refuses any other name.
    DeleteTest {
        /// Paths like Music/gmm-probe-20261207-101500-write.mp3
        paths: Vec<String>,
        /// Delete every gmm-probe-* file in Music/, Podcasts/ and Audiobooks/, and every
        /// gmm-probe-* folder there with the files in it (playlist-test's track folder).
        #[arg(long)]
        all_probe_files: bool,
        /// Delete only the files and folders (with the files in them) of the run with this
        /// stamp (YYYYMMDD-HHMMSS): names starting with exactly gmm-probe-<STAMP>-, in Music/,
        /// Podcasts/ and Audiobooks/. Repeatable.
        #[arg(long = "stamp", value_name = "STAMP", conflicts_with_all = ["all_probe_files", "paths"])]
        stamps: Vec<String>,
    },
    /// Free and total space as the watch reports it.
    Space,
    /// Send four tagged MP3s for the category rule (research check 5).
    CategoryTest {
        /// Also send case E: an .m4b with no genre into Music/.
        #[arg(long)]
        with_m4b: bool,
    },
    /// Send the same gmm-probe-* path twice (research check 9). Can burn that name on the watch.
    OverwriteTest {
        /// Required: you accept that this one throwaway name may stay unusable until a factory reset.
        #[arg(long)]
        yes_burn_a_name: bool,
        /// Delete the first copy before sending the second (the "remembered name" variant).
        #[arg(long)]
        after_delete: bool,
        #[arg(long, default_value = "Music")]
        folder: String,
    },
    /// All readable properties of every audio file, to probe/out/snapshot-*.json (git-ignored).
    Snapshot {
        /// A word to put in the file name, e.g. before or after.
        #[arg(long)]
        label: Option<String>,
        /// Only these root folders (default: every root folder except GARMIN).
        #[arg(long = "root")]
        roots: Vec<String>,
    },
    /// Compare two snapshots.
    Diff { before: PathBuf, after: PathBuf },
    /// Write three test tracks into Music/gmm-probe-<stamp>-pl/ and four test playlists
    /// (A .m3u8 LF full paths, B .m3u8 CRLF paths from Music/, C .m3u with #EXTINF, D a
    /// playlist object with references), then read back what the watch made of each.
    PlaylistTest {
        /// Write only these forms, comma separated, e.g. A,D (default: all four).
        #[arg(long)]
        only: Option<String>,
        /// Make D with SendObjectInfo alone (no zero-length SendObject before SetObjectReferences).
        #[arg(long)]
        d_without_send_object: bool,
        /// Write nothing: show what the watch has now for an earlier run's stamp
        /// (YYYYMMDD-HHMMSS): the track folder with handles, each list's bytes and references.
        #[arg(long, value_name = "STAMP", conflicts_with_all = ["only", "d_without_send_object"])]
        look: Option<String>,
        /// Round 2: five tracks with real-world names (spaces, & ( ) , ' #, non-ASCII, 120
        /// characters) in Music/gmm-probe-<stamp>-pl2/, list N (form A, with an entry whose
        /// file is not there), list R (sent, deleted, sent again in the other order).
        #[arg(long, conflicts_with_all = ["only", "d_without_send_object", "look"])]
        round2: bool,
        /// Round 3: three tracks in Music/gmm-probe-<stamp>-pl3/, list T (one, two, one, three,
        /// one) and list U (two, two): does a repeated track survive the watch's rewrite?
        #[arg(long, conflicts_with_all = ["only", "d_without_send_object", "look", "round2"])]
        round3: bool,
    },
    /// Look at what the app's test suite left in the audio folders and the watch cannot list:
    /// gmm-test-* folders and objects without a description. With --delete remove exactly those.
    StuckTestFolders {
        #[arg(long)]
        delete: bool,
        /// Objects without a description are deleted only above this handle (the highest
        /// handle known from before the test run), e.g. 0x1000076.
        #[arg(long, value_parser = parse_handle)]
        made_after: Option<u32>,
    },
}

/// A handle as a number, decimal or 0x-prefixed hex.
fn parse_handle(text: &str) -> Result<u32, std::num::ParseIntError> {
    match text.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => text.parse(),
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let virtual_dir = match (cli.virtual_dir, cli.virtual_watch) {
        (Some(d), _) => Some(d),
        (None, true) => Some(watch::default_virtual_dir()),
        (None, false) => None,
    };
    let opts = watch::Opts {
        timeout: Duration::from_secs(cli.timeout_secs),
        virtual_dir,
        use_prop_list: !cli.no_prop_list,
    };
    if opts.virtual_dir.is_some() && matches!(cli.cmd, Cmd::Identify) {
        eprintln!("identify looks at real USB devices only; it has no virtual mode");
        return ExitCode::from(1);
    }
    let started = std::time::Instant::now();
    let result: anyhow::Result<()> = match &cli.cmd {
        Cmd::Identify => identify::run(),
        Cmd::Info => info::run(&opts).await,
        Cmd::Tree { compare } => look::tree(&opts, *compare).await,
        Cmd::MediaFolders => look::media_folders(&opts).await,
        Cmd::WriteTest { folder, size_mb } => writes::write_test(&opts, folder, *size_mb).await,
        Cmd::DeleteTest {
            paths,
            all_probe_files,
            stamps,
        } => writes::delete_test(&opts, paths, *all_probe_files, stamps).await,
        Cmd::Space => look::space(&opts).await,
        Cmd::CategoryTest { with_m4b } => writes::category_test(&opts, *with_m4b).await,
        Cmd::OverwriteTest {
            yes_burn_a_name,
            after_delete,
            folder,
        } => writes::overwrite_test(&opts, folder, *after_delete, *yes_burn_a_name).await,
        Cmd::Snapshot { label, roots } => snapshot::snapshot(&opts, label.as_deref(), roots)
            .await
            .map(|_| ()),
        Cmd::Diff { before, after } => snapshot::diff(before, after),
        Cmd::PlaylistTest {
            look: Some(stamp), ..
        } => playlist::look(&opts, stamp).await,
        Cmd::PlaylistTest { round2: true, .. } => playlist::round2(&opts).await,
        Cmd::PlaylistTest { round3: true, .. } => playlist::round3(&opts).await,
        Cmd::PlaylistTest {
            only,
            d_without_send_object,
            look: None,
            round2: false,
            round3: false,
        } => playlist::run(&opts, only.as_deref(), *d_without_send_object).await,
        Cmd::StuckTestFolders { delete, made_after } => {
            stuck::run(&opts, *delete, *made_after).await
        }
    };
    println!("  [{:>10}] total", watch::secs(started.elapsed()));
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!();
            if e.downcast_ref::<transfer::GuardRefusal>().is_some() {
                eprintln!("{e}");
                ExitCode::from(2)
            } else {
                eprintln!("error: {e:#}");
                ExitCode::from(1)
            }
        }
    }
}
