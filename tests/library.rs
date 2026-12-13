//! Tests at the Library seam: library folders in, items out. Each test builds
//! a small library tree from the fixtures in a temp folder.

mod common;

use common::put;
use garmin_music_manager::config::LibraryConfig;
use garmin_music_manager::library::{self, Unit};

fn music(folder: &std::path::Path) -> LibraryConfig {
    LibraryConfig {
        music: vec![folder.to_path_buf()],
        ..Default::default()
    }
}

#[test]
fn a_folder_of_tagged_tracks_is_one_album_named_from_its_tags() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "some folder/a.mp3", "evening.mp3");
    put(dir.path(), "some folder/b.mp3", "morning.mp3");

    let library = library::scan(&music(dir.path()), None);

    let units = library.units();
    assert_eq!(units.len(), 1);
    let Unit::Album(album) = units[0] else {
        panic!("not an album: {:?}", units[0]);
    };
    assert_eq!(album.name, "First Light");
    assert_eq!(album.artist.as_deref(), Some("Fixture Band"));
    let titles: Vec<&str> = album.tracks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["Morning Song", "Evening Song"]);
}

#[test]
fn an_audio_file_directly_in_a_music_folder_is_a_loose_track() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "rain.mp3", "rain.mp3");

    let library = library::scan(&music(dir.path()), None);

    let units = library.units();
    assert_eq!(units.len(), 1);
    let Unit::Track(track) = units[0] else {
        panic!("not a loose track: {:?}", units[0]);
    };
    assert_eq!(track.title, "Rain Song");
    assert_eq!(track.tags.artist.as_deref(), Some("Other Band"));
    assert_eq!(track.tags.album.as_deref(), Some("Second Wind"));
}

#[test]
fn untagged_tracks_take_their_names_from_the_folder_and_the_file_and_are_not_hidden() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "Live at Home/01 Opening.mp3", "untagged.mp3");
    put(dir.path(), "Live at Home/02 Encore.flac", "untagged.flac");

    let library = library::scan(&music(dir.path()), None);

    let units = library.units();
    assert_eq!(units.len(), 1);
    let Unit::Album(album) = units[0] else {
        panic!("not an album: {:?}", units[0]);
    };
    assert_eq!(album.name, "Live at Home");
    assert_eq!(album.artist, None);
    assert!(!album.artists_mixed);
    let titles: Vec<&str> = album.tracks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["01 Opening", "02 Encore"]);
}

#[test]
fn tracks_that_disagree_on_album_and_artist_give_the_folder_name_and_mixed_artists() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "Mixtape/a.mp3", "morning.mp3");
    put(dir.path(), "Mixtape/b.mp3", "rain.mp3");

    let library = library::scan(&music(dir.path()), None);

    let Unit::Album(album) = library.units()[0] else {
        panic!("not an album");
    };
    assert_eq!(album.name, "Mixtape");
    assert_eq!(album.artist, None);
    assert!(album.artists_mixed);
}

#[test]
fn each_file_says_whether_the_watch_needs_it_converted_and_other_files_are_ignored() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "untagged.mp3",
        "untagged.m4a",
        "untagged.m4b",
        "untagged.wav",
        "untagged.flac",
        "untagged.ogg",
        "untagged.opus",
        "untagged.wma",
        "alac.m4a",
    ] {
        put(dir.path(), &format!("Formats/{name}"), name);
    }
    common::put_text(dir.path(), "Formats/cover.jpg", "not a picture");
    common::put_text(dir.path(), "Formats/list.m3u", "a.mp3\n");
    common::put_text(dir.path(), "Formats/notes.txt", "notes");

    let library = library::scan(&music(dir.path()), None);

    let Unit::Album(album) = library.units()[0] else {
        panic!("not an album");
    };
    let mut seen: Vec<(String, String, bool)> = album
        .tracks
        .iter()
        .map(|t| (t.title.clone(), t.format.clone(), t.needs_converting))
        .collect();
    seen.sort();
    let expected = [
        ("alac", "alac", true),
        ("untagged", "flac", true),
        ("untagged", "m4a", false),
        ("untagged", "m4b", false),
        ("untagged", "mp3", false),
        ("untagged", "ogg", true),
        ("untagged", "opus", true),
        ("untagged", "wav", false),
        ("untagged", "wma", true),
    ];
    let expected: Vec<(String, String, bool)> = expected
        .iter()
        .map(|(t, f, n)| (t.to_string(), f.to_string(), *n))
        .collect();
    assert_eq!(seen, expected);
}

#[test]
fn hidden_and_trash_folders_and_hidden_files_are_skipped() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "Kept/a.mp3", "morning.mp3");
    put(dir.path(), "Kept/._a.mp3", "untagged.mp3");
    put(dir.path(), ".hidden/a.mp3", "untagged.mp3");
    put(dir.path(), "#recycle/Old/a.mp3", "untagged.mp3");
    put(dir.path(), "Network Trash Folder/a.mp3", "untagged.mp3");
    put(dir.path(), "Temporary Items/a.mp3", "untagged.mp3");
    put(dir.path(), ".Trashes/501/a.mp3", "untagged.mp3");
    put(dir.path(), "$RECYCLE.BIN/a.mp3", "untagged.mp3");
    put(dir.path(), "Kept/@eaDir/a.mp3/x.mp3", "untagged.mp3");

    let library = library::scan(&music(dir.path()), None);

    let units = library.units();
    assert_eq!(units.len(), 1, "{units:#?}");
    let Unit::Album(album) = units[0] else {
        panic!("not an album");
    };
    assert_eq!(album.name, "First Light");
    assert_eq!(album.tracks.len(), 1);
}

fn podcasts(folder: &std::path::Path) -> LibraryConfig {
    LibraryConfig {
        podcasts: vec![folder.to_path_buf()],
        ..Default::default()
    }
}

#[test]
fn a_podcast_folder_is_a_show_with_its_episodes_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let old = put(dir.path(), "Tagged Show/old.mp3", "episode.mp3");
    let new = put(
        dir.path(),
        "Tagged Show/2026/new episode.mp3",
        "untagged.mp3",
    );
    let middle = put(dir.path(), "Tagged Show/middle.mp3", "untagged.mp3");
    common::set_modified(&old, 1_700_000_000);
    common::set_modified(&middle, 1_750_000_000);
    common::set_modified(&new, 1_760_000_000);
    put(dir.path(), "Plain Show/one.mp3", "untagged.mp3");

    let library = library::scan(&podcasts(dir.path()), None);

    let shows: Vec<_> = library
        .units()
        .into_iter()
        .map(|unit| match unit {
            Unit::Show(show) => show,
            other => panic!("not a show: {other:?}"),
        })
        .collect();
    assert_eq!(shows.len(), 2);
    let names: Vec<&str> = shows.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Plain Show", "Fixture Show"]);
    let episodes: Vec<(&str, i64)> = shows[1]
        .episodes
        .iter()
        .map(|e| (e.title.as_str(), e.modified))
        .collect();
    assert_eq!(
        episodes,
        [
            ("new episode", 1_760_000_000),
            ("middle", 1_750_000_000),
            ("Episode One", 1_700_000_000)
        ]
    );
}

#[test]
fn an_audiobook_folder_or_a_single_file_is_one_book() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "Tagged Book/CD1/01.m4b", "book.m4b");
    put(dir.path(), "Tagged Book/CD2/01.mp3", "untagged.mp3");
    put(dir.path(), "Short Story.mp3", "untagged.mp3");
    put(dir.path(), "Untagged Book/part 1.mp3", "untagged.mp3");
    let config = LibraryConfig {
        audiobooks: vec![dir.path().to_path_buf()],
        ..Default::default()
    };

    let library = library::scan(&config, None);

    let books: Vec<(&str, Option<&str>, usize)> = library
        .units()
        .into_iter()
        .map(|unit| match unit {
            Unit::Book(book) => (
                book.title.as_str(),
                book.author.as_deref(),
                book.files.len(),
            ),
            other => panic!("not a book: {other:?}"),
        })
        .collect();
    assert_eq!(
        books,
        [
            ("Short Story", None, 1),
            ("Fixture Book", Some("Fixture Author"), 2),
            ("Untagged Book", None, 1),
        ]
    );
}

fn kinds_and_ids(library: &library::Library) -> Vec<(library::Kind, String)> {
    library
        .units()
        .into_iter()
        .map(|unit| (unit.kind(), unit.id().to_string()))
        .collect()
}

#[test]
fn where_library_folders_nest_the_deepest_one_decides_the_kind() {
    let dir = tempfile::tempdir().unwrap();
    let share = dir.path().join("Share");
    put(&share, "Band/Album/a.mp3", "morning.mp3");
    put(&share, "Podcasts/Show/ep.mp3", "episode.mp3");
    put(&share, "Podcasts/Books/Book/01.mp3", "untagged.mp3");
    let config = LibraryConfig {
        music: vec![share.clone()],
        podcasts: vec![share.join("Podcasts")],
        audiobooks: vec![share.join("Podcasts").join("Books")],
        ..Default::default()
    };

    let library = library::scan(&config, None);

    use library::Kind::*;
    assert_eq!(
        kinds_and_ids(&library),
        [
            (Music, "music:Band/Album".to_string()),
            (Podcast, "podcast:Show".to_string()),
            (Audiobook, "audiobook:Book".to_string()),
        ]
    );
}

#[test]
fn a_star_in_a_library_folder_matches_every_folder_there_but_not_trash() {
    let dir = tempfile::tempdir().unwrap();
    let share = dir.path().join("Share");
    put(&share, "Band/Album/a.mp3", "morning.mp3");
    put(&share, "Talk/Podcasts/Show/ep.mp3", "episode.mp3");
    put(&share, "News/Podcasts/Daily/ep.mp3", "untagged.mp3");
    put(&share, "#recycle/Podcasts/Old/ep.mp3", "untagged.mp3");
    let config = LibraryConfig {
        music: vec![share.clone()],
        podcasts: vec![share.join("*").join("Podcasts")],
        ..Default::default()
    };

    let library = library::scan(&config, None);

    use library::Kind::*;
    assert_eq!(
        kinds_and_ids(&library),
        [
            (Music, "music:Band/Album".to_string()),
            (Podcast, "podcast:News/Podcasts/Daily".to_string()),
            (Podcast, "podcast:Talk/Podcasts/Show".to_string()),
        ]
    );
}

/// Every id in the library: pick units and the files inside them.
fn all_ids(library: &library::Library) -> Vec<String> {
    let mut ids = Vec::new();
    for unit in library.units() {
        ids.push(unit.id().to_string());
        let files: Vec<&library::AudioFile> = match unit {
            Unit::Album(album) => album.tracks.iter().collect(),
            Unit::Track(track) => vec![track],
            Unit::Show(show) => show.episodes.iter().collect(),
            Unit::Book(book) => book.files.iter().collect(),
        };
        ids.extend(files.iter().map(|f| f.id.clone()));
    }
    ids
}

fn small_share(share: &std::path::Path) -> LibraryConfig {
    put(share, "Music/Band/Album/a.mp3", "morning.mp3");
    put(share, "Music/loose.mp3", "rain.mp3");
    put(share, "Talk/Podcasts/Show/ep.mp3", "episode.mp3");
    put(share, "Books/Book/01.m4b", "book.m4b");
    LibraryConfig {
        music: vec![share.join("Music")],
        podcasts: vec![share.join("*").join("Podcasts")],
        audiobooks: vec![share.join("Books")],
        ..Default::default()
    }
}

#[test]
fn ids_are_the_same_when_the_library_is_mounted_somewhere_else() {
    let here = tempfile::tempdir().unwrap();
    let there = tempfile::tempdir().unwrap();
    let mounted_here = here.path().join("mnt").join("share");
    let mounted_there = there.path().join("Volumes").join("other name");

    let ids_here = all_ids(&library::scan(&small_share(&mounted_here), None));
    let ids_there = all_ids(&library::scan(&small_share(&mounted_there), None));

    assert_eq!(
        ids_here,
        [
            "music:Band/Album",
            "music:Band/Album/a.mp3",
            "music:loose.mp3",
            "music:loose.mp3",
            "podcast:Talk/Podcasts/Show",
            "podcast:Talk/Podcasts/Show/ep.mp3",
            "audiobook:Book",
            "audiobook:Book/01.m4b",
        ]
    );
    assert_eq!(ids_here, ids_there);
}

#[test]
fn an_unreachable_folder_is_reported_by_path_while_the_others_still_load() {
    let dir = tempfile::tempdir().unwrap();
    let music_folder = dir.path().join("Music");
    put(&music_folder, "Band/Album/a.mp3", "morning.mp3");
    let not_mounted = dir.path().join("not mounted").join("Podcasts");
    let config = LibraryConfig {
        music: vec![music_folder.clone()],
        podcasts: vec![not_mounted.clone()],
        ..Default::default()
    };

    let library = library::scan(&config, None);

    assert_eq!(kinds_and_ids(&library).len(), 1);
    let folders: Vec<(&std::path::Path, library::Kind, Option<bool>)> = library
        .folders()
        .iter()
        .map(|f| (f.path.as_path(), f.kind, f.reachable))
        .collect();
    assert_eq!(
        folders,
        [
            (music_folder.as_path(), library::Kind::Music, Some(true)),
            (not_mounted.as_path(), library::Kind::Podcast, Some(false)),
        ]
    );
}

fn titles(library: &library::Library) -> Vec<String> {
    let mut titles = Vec::new();
    for unit in library.units() {
        match unit {
            Unit::Album(album) => titles.extend(album.tracks.iter().map(|t| t.title.clone())),
            Unit::Track(track) => titles.push(track.title.clone()),
            Unit::Show(show) => titles.extend(show.episodes.iter().map(|e| e.title.clone())),
            Unit::Book(book) => titles.extend(book.files.iter().map(|f| f.title.clone())),
        }
    }
    titles
}

#[test]
fn a_rescan_picks_up_an_added_a_changed_and_a_removed_file() {
    let dir = tempfile::tempdir().unwrap();
    let changed = put(dir.path(), "Album/1.mp3", "morning.mp3");
    let removed = put(dir.path(), "Album/2.mp3", "evening.mp3");
    common::set_modified(&changed, 1_700_000_000);
    let config = music(dir.path());
    let first = library::scan(&config, None);
    assert_eq!(titles(&first), ["Morning Song", "Evening Song"]);

    std::fs::copy(common::fixture("rain.mp3"), &changed).unwrap();
    common::set_modified(&changed, 1_700_000_100);
    std::fs::remove_file(&removed).unwrap();
    put(dir.path(), "Album/3.mp3", "untagged.mp3");
    let second = library::scan(&config, Some(&first));

    assert_eq!(titles(&second), ["Rain Song", "3"]);
}

/// Every file below `dir`, as paths relative to it.
fn tree(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path.clone());
            }
            found.push(path.strip_prefix(dir).unwrap().to_path_buf());
        }
    }
    found.sort();
    found
}

#[test]
fn the_last_scan_is_kept_in_the_cache_folder_and_loads_without_the_library_folders() {
    let dir = tempfile::tempdir().unwrap();
    let share = dir.path().join("share");
    let config = small_share(&share);
    let cache = dir.path().join("cache");
    let library_before = tree(&share);
    let scanned = library::scan(&config, None);

    scanned.save_index(&cache).unwrap();
    assert_eq!(
        tree(&share),
        library_before,
        "the scan wrote into the library"
    );
    std::fs::remove_dir_all(&share).unwrap();
    let loaded = library::Library::load_index(&cache, &config).unwrap();

    assert_eq!(all_ids(&loaded), all_ids(&scanned));
    assert_eq!(titles(&loaded), titles(&scanned));
    assert_eq!(loaded.folders(), scanned.folders());
    let other = music(dir.path());
    assert!(library::Library::load_index(&cache, &other).is_none());
}

#[test]
fn search_over_20000_tracks_answers_within_200_ms() {
    let dir = tempfile::tempdir().unwrap();
    let one = put(dir.path(), "one.mp3", "untagged.mp3");
    let root = dir.path().join("Music");
    let words = [
        "amber", "blue", "cedar", "dawn", "ember", "frost", "glass", "harbor", "iris", "jade",
    ];
    let mut tracks = 0;
    for artist in 0..110 {
        for album in 0..14 {
            let folder = root.join(format!(
                "{} {artist}/{} {} {album}",
                words[artist % 10],
                words[album % 10],
                words[(artist + album) % 10]
            ));
            std::fs::create_dir_all(&folder).unwrap();
            for track in 0..13 {
                let name = format!("{track:02} {} song.mp3", words[(track * 7 + album) % 10]);
                std::fs::hard_link(&one, folder.join(name)).unwrap();
                tracks += 1;
            }
        }
    }
    assert!(tracks >= 20_000, "{tracks}");
    let library = library::scan(&music(&root), None);
    assert_eq!(library.files().count(), tracks);

    for query in ["frost song", "Amber 42", "e", "no such words"] {
        let started = std::time::Instant::now();
        let hits = library.search(query);
        let took = started.elapsed();
        assert!(
            took < std::time::Duration::from_millis(200),
            "{query:?}: {took:?} for {} hits",
            hits.len()
        );
    }
}
