//! The keeper: holds the watch on its own thread, looks for it being plugged
//! in or unplugged, and keeps what it last saw for the HTTP API. Handlers
//! never wait on the watch; they read the keeper's last view, the same way
//! they read the scanner's last scan.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use super::{
    Session, Space, Stop, Watch, WatchError, WatchFile, WatchPlaylist, WatchTiming, audio_files,
};

/// What the keeper last saw.
#[derive(Clone, Debug)]
pub(crate) enum Seen {
    /// Not looked yet.
    Looking,
    /// No watch plugged in.
    None,
    /// A Garmin watch is plugged in but does not offer its music storage.
    /// `waiting`: for less than the grace, look after look, so the app
    /// waits calmly for it to switch by itself. `waking`: the app asked it
    /// to start again a moment ago (a wake), and waits for it.
    /// `wake_failed`: why the last wake could not be done, until the next
    /// wake or until the state changes.
    NotOffering {
        waiting: bool,
        waking: bool,
        wake_failed: Option<String>,
    },
    /// Another program holds the watch.
    Held,
    /// The watch was unplugged while the app ran, and is not back.
    Unplugged,
    /// The watch stopped answering and was let go.
    NotAnswering,
    /// The watch refused to show what is on it; the app let go of it.
    Failed(String),
    PluggedIn(Arc<OnWatch>),
}

/// A plugged-in watch, as last seen.
#[derive(Debug)]
pub(crate) struct OnWatch {
    pub name: String,
    pub space: Space,
    pub files: Arc<Vec<WatchFile>>,
    /// The folders the watch refused to list, by path from the top.
    pub unreadable_folders: Arc<Vec<String>>,
    /// The playlists in the watch's music folder, with their tracks, by
    /// path. The copy's preview plan uses them; the API does not show them
    /// yet.
    pub playlists: Arc<Vec<WatchPlaylist>>,
}

struct Shared {
    seen: Mutex<Seen>,
}

/// Work that needs the watch, run on the keeper's thread: the only thread
/// that touches the watch. It gets the session the keeper holds (or why
/// there is none) and gives what to do once the keeper has looked at the
/// watch again afterwards.
pub(crate) type Job =
    Box<dyn FnOnce(Result<&mut dyn Session, WatchError>) -> Box<dyn FnOnce() + Send> + Send>;

/// Runs each time the keeper takes hold of the watch, before it looks.
pub(crate) type OnOpen = Box<dyn Fn(&mut dyn Session) + Send>;

/// Why the keeper is woken before its next look.
enum Call {
    Retry,
    /// Wake a watch that is plugged in but not offering its storage.
    WakeTheWatch,
    Job(Job),
}

/// The handle the API holds. Dropping it ends the keeper's thread.
pub(crate) struct Keeper {
    shared: Arc<Shared>,
    simulated: bool,
    wake: Mutex<mpsc::Sender<Call>>,
}

impl Keeper {
    pub fn start(watch: Box<dyn Watch>, timing: WatchTiming, on_open: OnOpen) -> Keeper {
        let shared = Arc::new(Shared {
            seen: Mutex::new(Seen::Looking),
        });
        let simulated = watch.is_simulated();
        let (wake, woken) = mpsc::channel();
        let thread_shared = shared.clone();
        std::thread::Builder::new()
            .name("watch keeper".to_string())
            .spawn(move || run(thread_shared, watch, timing, on_open, woken))
            .expect("can start the watch keeper thread");
        Keeper {
            shared,
            simulated,
            wake: Mutex::new(wake),
        }
    }

    pub fn seen(&self) -> Seen {
        self.shared.seen.lock().unwrap().clone()
    }

    /// Looks for the watch again now, without waiting for the next look.
    pub fn retry(&self) {
        let _ = self.wake.lock().unwrap().send(Call::Retry);
    }

    /// Wakes a watch that is plugged in but not offering its music storage
    /// ([`Watch::wake`]), then looks for it again. Does nothing in any other
    /// state.
    pub fn wake_the_watch(&self) {
        let _ = self.wake.lock().unwrap().send(Call::WakeTheWatch);
    }

    /// Runs `job` on the keeper's thread as soon as it is free. The keeper's
    /// looks wait while the job runs; afterwards it reads the watch's files
    /// again, then runs what the job gave back.
    pub fn run_job(&self, job: Job) {
        let _ = self.wake.lock().unwrap().send(Call::Job(job));
    }

    pub fn is_simulated(&self) -> bool {
        self.simulated
    }
}

fn run(
    shared: Arc<Shared>,
    watch: Box<dyn Watch>,
    timing: WatchTiming,
    on_open: OnOpen,
    woken: mpsc::Receiver<Call>,
) {
    let set = |seen: Seen| {
        let mut last = shared.seen.lock().unwrap();
        if std::mem::discriminant(&*last) != std::mem::discriminant(&seen) {
            log(&seen);
        }
        *last = seen;
    };
    let open = || {
        watch.open(timing.limits).map(|mut session| {
            on_open(session.as_mut());
            session
        })
    };
    // The watch while this program holds it, and how it last looked.
    let mut held: Option<(Box<dyn Session>, Arc<OnWatch>)> = None;
    let mut wake: Option<Call> = None;
    // Since when the watch has been seen not offering its storage, look
    // after look.
    let mut not_offering_since: Option<Instant> = None;
    // When the watch was last woken, until it is in or something else
    // happens.
    let mut woken_at: Option<Instant> = None;
    // Why the last wake could not be done, until the next wake or until
    // the state changes.
    let mut wake_failed: Option<String> = None;
    loop {
        let mut after_job: Option<Box<dyn FnOnce() + Send>> = None;
        if let Some(Call::WakeTheWatch) = wake {
            // Only ever when the watch is not offering its storage, so a wake
            // never touches a watch that is in.
            let not_offering = matches!(*shared.seen.lock().unwrap(), Seen::NotOffering { .. });
            if held.is_none() && not_offering {
                match watch.wake() {
                    Ok(()) => {
                        woken_at = Some(Instant::now());
                        wake_failed = None;
                    }
                    Err(why) => {
                        eprintln!("gmm: the watch could not be started again: {why}");
                        woken_at = None;
                        wake_failed = Some(why);
                    }
                }
            }
            wake = None;
        }
        let looked = match (held.take(), wake.take()) {
            (held, Some(Call::Job(job))) => {
                let session = match held {
                    Some((session, _)) => Ok(session),
                    None => open(),
                };
                match session {
                    Ok(mut session) => {
                        after_job = Some(job(Ok(session.as_mut())));
                        look(session.as_mut()).map(|on_watch| (session, Arc::new(on_watch)))
                    }
                    Err(error) => {
                        after_job = Some(job(Err(error.clone())));
                        Err(error)
                    }
                }
            }
            (None, _) => open().and_then(|mut session| {
                let on_watch = Arc::new(look(session.as_mut())?);
                Ok((session, on_watch))
            }),
            (Some((mut session, _)), Some(Call::Retry)) => {
                look(session.as_mut()).map(|on_watch| (session, Arc::new(on_watch)))
            }
            (Some((mut session, before)), None | Some(Call::WakeTheWatch)) => {
                // Between Retries only the space is read: it is cheap, and
                // it is how an unplugged watch is noticed.
                session
                    .space(&Stop::new())
                    .map(|space| {
                        Arc::new(OnWatch {
                            name: before.name.clone(),
                            space,
                            files: before.files.clone(),
                            unreadable_folders: before.unreadable_folders.clone(),
                            playlists: before.playlists.clone(),
                        })
                    })
                    .map(|on_watch| (session, on_watch))
            }
        };
        if !matches!(looked, Err(WatchError::NotOffering)) {
            not_offering_since = None;
            wake_failed = None;
        }
        if !matches!(looked, Err(WatchError::NotOffering | WatchError::NoWatch)) {
            woken_at = None;
        }
        // A woken watch leaves USB for a while before it comes back: until
        // it is in, or the wait is over, the app keeps saying it is waking.
        let waking = woken_at.is_some_and(|at| at.elapsed() < timing.after_wake);
        match looked {
            Ok((session, on_watch)) => {
                set(Seen::PluggedIn(on_watch.clone()));
                held = Some((session, on_watch));
            }
            Err(WatchError::NoWatch) if waking => set(Seen::NotOffering {
                waiting: false,
                waking,
                wake_failed: None,
            }),
            Err(WatchError::NoWatch) => {
                // Once unplugged, the watch stays "unplugged" until it is back.
                let unplugged = matches!(*shared.seen.lock().unwrap(), Seen::Unplugged);
                if !unplugged {
                    set(Seen::None);
                }
            }
            Err(WatchError::NotOffering) => {
                let since = *not_offering_since.get_or_insert_with(Instant::now);
                set(Seen::NotOffering {
                    waiting: !waking
                        && wake_failed.is_none()
                        && since.elapsed() < timing.not_offering_grace,
                    waking,
                    wake_failed: wake_failed.clone(),
                });
            }
            Err(error) => set(lost(error)),
        }
        if let Some(after) = after_job {
            after();
        }
        wake = match woken.recv_timeout(timing.poll) {
            Ok(wake) => Some(wake),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
    }
}

/// What the app shows after `error`.
fn lost(error: WatchError) -> Seen {
    match error {
        WatchError::HeldElsewhere => Seen::Held,
        WatchError::Unplugged => Seen::Unplugged,
        WatchError::NotAnswering => Seen::NotAnswering,
        WatchError::NoWatch => Seen::None,
        WatchError::NotOffering => Seen::NotOffering {
            waiting: false,
            waking: false,
            wake_failed: None,
        },
        WatchError::Refused(_) | WatchError::Stopped => Seen::Failed(error.to_string()),
    }
}

/// Reads the watch's name, space and audio files.
fn look(session: &mut dyn Session) -> Result<OnWatch, WatchError> {
    let stop = Stop::new();
    let name = session.name();
    let space = session.space(&stop)?;
    let walked = audio_files(session, &stop)?;
    Ok(OnWatch {
        name,
        space,
        files: Arc::new(walked.files),
        unreadable_folders: Arc::new(walked.unreadable_folders),
        playlists: Arc::new(walked.playlists),
    })
}

/// One line on stderr when the watch's state changes. Only the watch's name
/// and counts: nothing read from the watch's identity file.
fn log(seen: &Seen) {
    match seen {
        Seen::Looking => {}
        Seen::None => eprintln!("gmm: no watch found"),
        Seen::NotOffering { .. } => {
            eprintln!("gmm: a Garmin watch is plugged in but not offering its music storage")
        }
        Seen::Held => eprintln!("gmm: another program holds the watch"),
        Seen::Unplugged => eprintln!("gmm: the watch was unplugged"),
        Seen::NotAnswering => eprintln!("gmm: the watch stopped answering; let go of it"),
        Seen::Failed(why) => eprintln!("gmm: the watch: {why}"),
        Seen::PluggedIn(on_watch) => eprintln!(
            "gmm: watch plugged in: {}, {} audio files",
            on_watch.name,
            on_watch.files.len()
        ),
    }
}
