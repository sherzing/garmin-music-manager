//! The watch.
//!
//! PROVISIONAL: bead garmin-music-manager-0n9.7 replaces this with the watch
//! port (list, free space, send, delete, read) and the simulated watch. Until
//! then the app only knows that there is no watch.

/// Placeholder for the watch port.
pub trait Watch: Send + Sync + 'static {}

/// No watch at all. The status reports `watch: none`.
pub struct NoWatch;

impl Watch for NoWatch {}
