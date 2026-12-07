//! Tests at the Library seam for the first scan (spec L3): a large folder
//! lists what has been read so far while the scan goes on, not only when
//! the whole folder is done.

mod common;

use std::sync::Mutex;
use std::time::Duration;

use common::put;
use garmin_music_manager::config::LibraryConfig;
use garmin_music_manager::library::{self, Library, ScanEvent, Unit};

/// One music folder with three albums of two untagged tracks each.
fn three_albums(dir: &std::path::Path) -> LibraryConfig {
    for album in ["A", "B", "C"] {
        put(dir, &format!("{album}/1.mp3"), "untagged.mp3");
        put(dir, &format!("{album}/2.mp3"), "untagged.mp3");
    }
    LibraryConfig {
        music: vec![dir.to_path_buf()],
        ..Default::default()
    }
}

/// Each album in the library with its number of tracks.
fn albums(library: &Library) -> Vec<(String, usize)> {
    library
        .units()
        .into_iter()
        .map(|unit| match unit {
            Unit::Album(album) => (album.id.clone(), album.tracks.len()),
            other => panic!("not an album: {other:?}"),
        })
        .collect()
}

/// The libraries a first scan publishes while it reads, with the interval
/// `every` between them.
fn published_while_reading(config: &LibraryConfig, every: Duration) -> Vec<Vec<(String, usize)>> {
    let seen = Mutex::new(Vec::new());
    library::scan_publishing(config, None, every, &|event| {
        if let ScanEvent::Growing(library) = event {
            seen.lock().unwrap().push(albums(library));
        }
    });
    seen.into_inner().unwrap()
}

#[test]
fn a_first_scan_publishes_the_albums_read_so_far_and_the_list_grows_until_the_scan_ends() {
    let dir = tempfile::tempdir().unwrap();
    let config = three_albums(dir.path());

    let published = published_while_reading(&config, Duration::ZERO);

    let counts: Vec<usize> = published.iter().map(Vec::len).collect();
    assert!(counts.contains(&1) && counts.contains(&2), "{published:?}");
    assert!(
        counts.windows(2).all(|w| w[0] <= w[1]),
        "shrank: {published:?}"
    );
    for library in &published {
        for (id, tracks) in library {
            assert_eq!(
                *tracks, 2,
                "{id} was published before all its tracks were read"
            );
        }
    }
}

#[test]
fn the_first_whole_album_is_published_at_once_and_the_next_only_after_the_interval() {
    let dir = tempfile::tempdir().unwrap();
    let config = three_albums(dir.path());

    let published = published_while_reading(&config, Duration::from_secs(3600));

    assert_eq!(published.len(), 1, "{published:?}");
    assert_eq!(published[0].len(), 1, "{published:?}");
}
