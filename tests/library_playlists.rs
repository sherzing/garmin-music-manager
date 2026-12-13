//! Tests at the Library seam for playlists (spec PL1 to PL5): library and
//! playlist folders in, playlists with their entries out. Each test builds
//! a small tree from the fixtures in a temp folder.

mod common;

use std::path::{Path, PathBuf};

use common::{put, put_bytes, put_text};
use garmin_music_manager::config::LibraryConfig;
use garmin_music_manager::library::{self, Entry, Kind, Library, Playlist, PlaylistFolder};

/// A share with a music folder (album "First Light": 1.mp3 and 2.mp3, loose
/// track rain.mp3), a podcast folder (show "Show", ep.mp3), an audiobook
/// folder (book "Book", 01.m4b) and the playlist folder `Playlists`, still
/// empty. Gives the config.
fn share(share: &Path) -> LibraryConfig {
    put(share, "Music/Band/First Light/1.mp3", "morning.mp3");
    put(share, "Music/Band/First Light/2.mp3", "evening.mp3");
    put(share, "Music/rain.mp3", "rain.mp3");
    put(share, "Podcasts/Show/ep.mp3", "episode.mp3");
    put(share, "Books/Book/01.m4b", "book.m4b");
    std::fs::create_dir_all(share.join("Playlists")).unwrap();
    LibraryConfig {
        music: vec![share.join("Music")],
        podcasts: vec![share.join("Podcasts")],
        audiobooks: vec![share.join("Books")],
        playlists: vec![share.join("Playlists")],
    }
}

/// The library's own file at `path`.
fn library_file(library: &Library, path: &Path) -> library::AudioFile {
    library
        .files()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("{} is not in the library", path.display()))
        .clone()
}

fn only_playlist(library: &Library) -> &Playlist {
    let playlists = library.playlists();
    assert_eq!(playlists.len(), 1, "{playlists:#?}");
    &playlists[0]
}

#[test]
fn a_playlist_file_in_a_playlist_folder_is_a_playlist_whose_entries_are_the_librarys_own_tracks() {
    let dir = tempfile::tempdir().unwrap();
    let share_path = dir.path().join("share");
    let config = share(&share_path);
    put_text(
        &share_path,
        "Playlists/Road Trip.m3u",
        "../Music/rain.mp3\n../Music/Band/First Light/2.mp3\n",
    );

    let library = library::scan(&config, None);

    let playlist = only_playlist(&library);
    assert_eq!(playlist.name, "Road Trip");
    assert_eq!(playlist.id, "playlist:Road Trip.m3u");
    assert_eq!(playlist.path, share_path.join("Playlists/Road Trip.m3u"));
    assert!(playlist.readable);
    let music = share_path.join("Music");
    assert_eq!(
        playlist.entries,
        [
            Entry::Track(library_file(&library, &music.join("rain.mp3"))),
            Entry::Track(library_file(
                &library,
                &music.join("Band/First Light/2.mp3")
            )),
        ]
    );
}

fn ids(library: &Library) -> Vec<&str> {
    library.playlists().iter().map(|p| p.id.as_str()).collect()
}

#[test]
fn playlist_files_count_only_in_playlist_folders_not_inside_music_podcast_or_audiobook_folders() {
    let dir = tempfile::tempdir().unwrap();
    let share_path = dir.path().join("share");
    let mut config = share(&share_path);
    put_text(&share_path, "Playlists/Mine.m3u", "../Music/rain.mp3\n");
    put_text(
        &share_path,
        "Playlists/Older/Kept.m3u8",
        "../../Music/rain.mp3\n",
    );
    put_text(&share_path, "Music/Band/First Light/album.m3u", "1.mp3\n");
    put_text(&share_path, "Podcasts/Show/show.m3u", "ep.mp3\n");
    put_text(&share_path, "Books/Book/book.m3u", "01.m4b\n");
    put_text(
        &share_path,
        "Elsewhere/Not named.m3u",
        "../Music/rain.mp3\n",
    );
    put_text(&share_path, "Playlists/notes.txt", "not a playlist");
    put_text(&share_path, "Playlists/old.pls", "[playlist]\n");

    config.playlists = vec![share_path.join("Playlists")];
    assert_eq!(
        ids(&library::scan(&config, None)),
        ["playlist:Mine.m3u", "playlist:Older/Kept.m3u8"]
    );

    // The whole share as a playlist folder: the lists inside the music,
    // podcast and audiobook folders still do not count.
    config.playlists = vec![share_path.clone()];
    assert_eq!(
        ids(&library::scan(&config, None)),
        [
            "playlist:Elsewhere/Not named.m3u",
            "playlist:Playlists/Mine.m3u",
            "playlist:Playlists/Older/Kept.m3u8",
        ]
    );

    // A music folder that is also named as a playlist folder: its lists count.
    config.playlists = vec![share_path.clone(), share_path.join("Music")];
    assert_eq!(
        ids(&library::scan(&config, None)),
        [
            "playlist:Band/First Light/album.m3u",
            "playlist:Elsewhere/Not named.m3u",
            "playlist:Playlists/Mine.m3u",
            "playlist:Playlists/Older/Kept.m3u8",
        ]
    );
}

/// The paths of the playlist's entries that are tracks, in order.
fn track_paths(playlist: &Playlist) -> Vec<PathBuf> {
    playlist
        .entries
        .iter()
        .map(|e| match e {
            Entry::Track(file) => file.path.clone(),
            other => panic!("not a track: {other:?}"),
        })
        .collect()
}

#[test]
fn a_playlist_reads_as_utf8_with_or_without_a_byte_order_mark_else_as_latin1_skipping_comments_and_empty_lines()
 {
    let dir = tempfile::tempdir().unwrap();
    let share_path = dir.path().join("share");
    let config = share(&share_path);
    let accented = put(&share_path, "Music/Café/Señor.mp3", "untagged.mp3");
    let rain = share_path.join("Music/rain.mp3");
    let lines = "#EXTM3U\r\n\r\n#EXTINF:1,Señor\r\n  ../Music/Café/Señor.mp3  \r\n\n\t../Music/rain.mp3\r\n";
    put_text(&share_path, "Playlists/plain.m3u8", lines);
    put_bytes(
        &share_path,
        "Playlists/marked.m3u8",
        "\u{FEFF}../Music/Café/Señor.mp3\n../Music/rain.mp3".as_bytes(),
    );
    let latin1: Vec<u8> = lines.chars().map(|c| u8::try_from(c).unwrap()).collect();
    put_bytes(&share_path, "Playlists/latin1.m3u", &latin1);

    let library = library::scan(&config, None);

    let read: Vec<(&str, Vec<PathBuf>)> = library
        .playlists()
        .iter()
        .map(|p| (p.name.as_str(), track_paths(p)))
        .collect();
    let both = vec![accented.clone(), rain.clone()];
    assert_eq!(
        read,
        [
            ("latin1", both.clone()),
            ("marked", both.clone()),
            ("plain", both)
        ]
    );
}

#[test]
fn entries_may_be_relative_absolute_or_with_backslashes_and_keep_their_order_and_repeats() {
    let dir = tempfile::tempdir().unwrap();
    let share_path = dir.path().join("share");
    let config = share(&share_path);
    let music = share_path.join("Music");
    let first = music.join("Band/First Light/1.mp3");
    let second = music.join("Band/First Light/2.mp3");
    let rain = music.join("rain.mp3");
    put_text(
        &share_path,
        "Playlists/Mixed.m3u",
        &format!(
            "..\\Music\\Band\\First Light\\2.mp3\n{}\n../Music/./Band/../rain.mp3\n..\\Music\\Band\\First Light\\2.mp3\n",
            first.display()
        ),
    );

    let library = library::scan(&config, None);

    assert_eq!(
        track_paths(only_playlist(&library)),
        [second.clone(), first, rain, second]
    );
}

#[test]
fn podcast_episodes_and_audiobook_files_are_left_out_and_missing_non_audio_or_url_entries_are_not_found()
 {
    let dir = tempfile::tempdir().unwrap();
    let share_path = dir.path().join("share");
    let config = share(&share_path);
    put_text(&share_path, "Playlists/notes.txt", "not audio");
    put_text(
        &share_path,
        "Playlists/Odd.m3u",
        "../Podcasts/Show/ep.mp3\n\
         ..\\Books\\Book\\01.m4b\n\
         ../Music/gone.mp3\n\
         notes.txt\n\
         http://radio.example/stream.mp3\n\
         ../Music/rain.mp3\n",
    );

    let library = library::scan(&config, None);

    let rain = library_file(&library, &share_path.join("Music/rain.mp3"));
    let written = |s: &str| s.to_string();
    assert_eq!(
        only_playlist(&library).entries,
        [
            Entry::LeftOut {
                written: written("../Podcasts/Show/ep.mp3"),
                kind: Kind::Podcast
            },
            Entry::LeftOut {
                written: written("..\\Books\\Book\\01.m4b"),
                kind: Kind::Audiobook
            },
            Entry::NotFound {
                written: written("../Music/gone.mp3")
            },
            Entry::NotFound {
                written: written("notes.txt")
            },
            Entry::NotFound {
                written: written("http://radio.example/stream.mp3")
            },
            Entry::Track(rain),
        ]
    );
}

/// The entry's track, or a panic.
fn track(entry: &Entry) -> &library::AudioFile {
    match entry {
        Entry::Track(file) => file,
        other => panic!("not a track: {other:?}"),
    }
}

#[test]
fn a_track_outside_the_library_folders_is_taken_by_its_tags_with_an_id_of_its_own_and_is_not_library_music()
 {
    let dir = tempfile::tempdir().unwrap();
    let share_path = dir.path().join("share");
    let config = share(&share_path);
    let units_before: Vec<String> = library::scan(&config, None)
        .units()
        .iter()
        .map(|u| u.id().to_string())
        .collect();
    let own = put(&share_path, "Playlists/Own/song.mp3", "morning.mp3");
    let elsewhere = put(dir.path(), "Elsewhere/untagged one.mp3", "untagged.mp3");
    put_text(
        &share_path,
        "Playlists/Outside.m3u",
        &format!("Own/song.mp3\n{}\n", elsewhere.display()),
    );

    let library = library::scan(&config, None);

    let entries = &only_playlist(&library).entries;
    assert_eq!(entries.len(), 2);
    let (own_track, elsewhere_track) = (track(&entries[0]), track(&entries[1]));
    assert_eq!(own_track.path, own);
    assert_eq!(own_track.id, "playlist-track:Own/song.mp3");
    assert_eq!(own_track.title, "Morning Song");
    assert_eq!(own_track.tags.artist.as_deref(), Some("Fixture Band"));
    assert_eq!(own_track.format, "mp3");
    assert!(!own_track.needs_converting);
    assert_eq!(elsewhere_track.path, elsewhere);
    // The path from the playlist folder (share/Playlists) to the file.
    assert_eq!(
        elsewhere_track.id,
        "playlist-track:../../Elsewhere/untagged one.mp3"
    );
    assert_eq!(elsewhere_track.title, "untagged one");
    // Being in a playlist does not make a file library music.
    let units_after: Vec<String> = library.units().iter().map(|u| u.id().to_string()).collect();
    assert_eq!(units_after, units_before);
    assert!(
        library
            .files()
            .all(|f| f.path != own && f.path != elsewhere)
    );
    assert!(
        library
            .search("Morning Song")
            .iter()
            .all(|hit| hit.unit.id() != own_track.id)
    );
}

#[test]
fn a_playlist_file_that_cannot_be_read_is_a_playlist_marked_not_readable_with_no_entries() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let share_path = dir.path().join("share");
    let config = share(&share_path);
    let locked = put_text(&share_path, "Playlists/Locked.m3u", "../Music/rain.mp3\n");
    put_text(&share_path, "Playlists/Open.m3u", "../Music/rain.mp3\n");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&locked).is_ok() {
        // Running as a user who reads everything (root): nothing to check.
        eprintln!("NOT RUN: this user can read a file with no read permission");
        return;
    }

    let library = library::scan(&config, None);

    let seen: Vec<(&str, bool, usize)> = library
        .playlists()
        .iter()
        .map(|p| (p.name.as_str(), p.readable, p.entries.len()))
        .collect();
    assert_eq!(seen, [("Locked", false, 0), ("Open", true, 1)]);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o644)).unwrap();
}

#[test]
fn an_unreachable_playlist_folder_is_reported_by_path_while_the_others_still_load() {
    let dir = tempfile::tempdir().unwrap();
    let share_path = dir.path().join("share");
    let mut config = share(&share_path);
    put_text(&share_path, "Playlists/Mine.m3u", "../Music/rain.mp3\n");
    let not_mounted = dir.path().join("not mounted").join("Playlists");
    config.playlists.push(not_mounted.clone());

    let library = library::scan(&config, None);

    assert_eq!(
        library.playlist_folders(),
        [
            PlaylistFolder {
                path: share_path.join("Playlists"),
                reachable: Some(true)
            },
            PlaylistFolder {
                path: not_mounted,
                reachable: Some(false)
            },
        ]
    );
    assert_eq!(ids(&library), ["playlist:Mine.m3u"]);
    assert_eq!(library.units().len(), 4);
}

/// Each playlist by name with its entries, tracks by title, the others as
/// `left out` or `not found`.
fn summary(library: &Library) -> Vec<(String, Vec<String>)> {
    library
        .playlists()
        .iter()
        .map(|p| {
            let entries = p
                .entries
                .iter()
                .map(|e| match e {
                    Entry::Track(file) => file.title.clone(),
                    Entry::LeftOut { .. } => "left out".to_string(),
                    Entry::NotFound { .. } => "not found".to_string(),
                })
                .collect();
            (p.name.clone(), entries)
        })
        .collect()
}

#[test]
fn a_rescan_picks_up_a_changed_a_new_and_a_removed_playlist_and_an_entry_whose_file_appeared() {
    let dir = tempfile::tempdir().unwrap();
    let share_path = dir.path().join("share");
    let config = share(&share_path);
    let changed = put_text(&share_path, "Playlists/Changed.m3u", "../Music/rain.mp3\n");
    common::set_modified(&changed, 1_700_000_000);
    let removed = put_text(&share_path, "Playlists/Removed.m3u", "../Music/rain.mp3\n");
    put_text(&share_path, "Playlists/Waiting.m3u", "Later/song.mp3\n");
    let first = library::scan(&config, None);
    assert_eq!(
        summary(&first),
        [
            ("Changed".to_string(), vec!["Rain Song".to_string()]),
            ("Removed".to_string(), vec!["Rain Song".to_string()]),
            ("Waiting".to_string(), vec!["not found".to_string()]),
        ]
    );

    put_text(
        &share_path,
        "Playlists/Changed.m3u",
        "../Music/Band/First Light/1.mp3\n../Music/rain.mp3\n",
    );
    common::set_modified(&changed, 1_700_000_100);
    std::fs::remove_file(&removed).unwrap();
    put_text(
        &share_path,
        "Playlists/New.m3u8",
        "../Podcasts/Show/ep.mp3\n",
    );
    put(&share_path, "Playlists/Later/song.mp3", "evening.mp3");
    let published = std::sync::Mutex::new(Vec::new());
    let second = library::scan_observed(&config, Some(&first), &|event| {
        if let library::ScanEvent::FolderDone(partial) = event {
            published.lock().unwrap().push(summary(partial));
        }
    });

    assert_eq!(
        summary(&second),
        [
            (
                "Changed".to_string(),
                vec!["Morning Song".to_string(), "Rain Song".to_string()]
            ),
            ("New".to_string(), vec!["left out".to_string()]),
            ("Waiting".to_string(), vec!["Evening Song".to_string()]),
        ]
    );
    let changed_playlist = second.playlist("playlist:Changed.m3u").unwrap();
    assert_eq!(changed_playlist.modified, 1_700_000_100);
    assert!(second.playlist("playlist:Removed.m3u").is_none());
    // While the rescan runs, the page keeps the last scan's playlists.
    let published = published.into_inner().unwrap();
    assert_eq!(published.len(), 3);
    assert!(
        published.iter().all(|p| *p == summary(&first)),
        "{published:#?}"
    );
}

#[test]
fn the_cached_index_keeps_the_playlists_for_the_same_playlist_folders_only() {
    let dir = tempfile::tempdir().unwrap();
    let share_path = dir.path().join("share");
    let mut config = share(&share_path);
    put_text(
        &share_path,
        "Playlists/Mine.m3u",
        "../Music/rain.mp3\nmissing.mp3\n",
    );
    let cache = dir.path().join("cache");
    let scanned = library::scan(&config, None);
    scanned.save_index(&cache).unwrap();
    std::fs::remove_dir_all(&share_path).unwrap();

    let loaded = Library::load_index(&cache, &config).unwrap();
    assert_eq!(loaded.playlists(), scanned.playlists());
    assert_eq!(loaded.playlist_folders(), scanned.playlist_folders());
    assert_eq!(
        loaded.playlist("playlist:Mine.m3u"),
        scanned.playlist("playlist:Mine.m3u")
    );

    // Other playlist folders: the units load, the playlists wait for a scan.
    let other = dir.path().join("Other lists");
    config.playlists = vec![other.clone()];
    let loaded = Library::load_index(&cache, &config).unwrap();
    assert_eq!(loaded.units().len(), scanned.units().len());
    assert!(loaded.playlists().is_empty());
    assert_eq!(
        loaded.playlist_folders(),
        [PlaylistFolder {
            path: other,
            reachable: None
        }]
    );
}

#[test]
fn the_dotfile_names_playlist_folders_under_library_with_home_expanded_and_none_when_missing() {
    use garmin_music_manager::config::Config;
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let with = put_text(
        dir.path(),
        "with.toml",
        "[library]\nmusic = [\"~/Music\"]\nplaylists = [\"~/Playlists\", \"/share/*/Lists\"]\n",
    );
    let without = put_text(
        dir.path(),
        "without.toml",
        "[library]\nmusic = [\"~/Music\"]\n",
    );

    let loaded = Config::load(&with, Some(&home)).unwrap();
    assert_eq!(
        loaded.config.library.playlists,
        [home.join("Playlists"), PathBuf::from("/share/*/Lists")]
    );
    let loaded = Config::load(&without, Some(&home)).unwrap();
    assert!(loaded.config.library.playlists.is_empty());
}

/// The ids of the playlists and of their tracks.
fn all_playlist_ids(library: &Library) -> Vec<String> {
    let mut ids = Vec::new();
    for playlist in library.playlists() {
        ids.push(playlist.id.clone());
        for entry in &playlist.entries {
            if let Entry::Track(file) = entry {
                ids.push(file.id.clone());
            }
        }
    }
    ids
}

#[test]
fn a_star_in_a_playlist_folder_matches_every_folder_there_and_ids_do_not_depend_on_where_the_share_is_mounted()
 {
    let ids_at = |mount: &Path| {
        let mut config = share(mount);
        put_text(
            mount,
            "Alice/Lists/Hers.m3u",
            "../../Music/rain.mp3\nsong.mp3\n",
        );
        put(mount, "Alice/Lists/song.mp3", "untagged.mp3");
        put_text(mount, "Bob/Lists/His.m3u", "../../Music/rain.mp3\n");
        put_text(mount, "Bob/Other/Not.m3u", "../../Music/rain.mp3\n");
        config.playlists = vec![mount.join("*").join("Lists")];
        all_playlist_ids(&library::scan(&config, None))
    };
    let here = tempfile::tempdir().unwrap();
    let there = tempfile::tempdir().unwrap();

    let ids_here = ids_at(&here.path().join("mnt").join("share"));
    let ids_there = ids_at(&there.path().join("Volumes").join("other name"));

    assert_eq!(
        ids_here,
        [
            "playlist:Alice/Lists/Hers.m3u",
            "music:rain.mp3",
            "playlist-track:Alice/Lists/song.mp3",
            "playlist:Bob/Lists/His.m3u",
            "music:rain.mp3",
        ]
    );
    assert_eq!(ids_here, ids_there);
}

#[test]
fn an_entry_in_other_upper_and_lower_case_is_the_librarys_own_track_or_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let share_path = dir.path().join("share");
    let config = share(&share_path);
    put_text(
        &share_path,
        "Playlists/Case.m3u",
        "../music/RAIN.MP3\n..\\MUSIC\\band\\first light\\1.Mp3\n../podcasts/show/EP.mp3\n",
    );

    let library = library::scan(&config, None);

    let music = share_path.join("Music");
    assert_eq!(
        only_playlist(&library).entries,
        [
            Entry::Track(library_file(&library, &music.join("rain.mp3"))),
            Entry::Track(library_file(
                &library,
                &music.join("Band/First Light/1.mp3")
            )),
            Entry::LeftOut {
                written: "../podcasts/show/EP.mp3".to_string(),
                kind: Kind::Podcast
            },
        ]
    );
}

#[test]
fn with_two_library_files_that_differ_only_in_case_the_exact_name_wins_and_a_third_spelling_is_not_guessed()
 {
    let dir = tempfile::tempdir().unwrap();
    let share_path = dir.path().join("share");
    let config = share(&share_path);
    let upper = put(&share_path, "Music/Twins/Song.mp3", "morning.mp3");
    let lower = share_path.join("Music/Twins/song.mp3");
    if lower.exists() {
        eprintln!("NOT RUN: this file system does not tell upper from lower case");
        return;
    }
    put(&share_path, "Music/Twins/song.mp3", "evening.mp3");
    put_text(
        &share_path,
        "Playlists/Twins.m3u",
        "../Music/Twins/song.mp3\n../Music/Twins/Song.mp3\n../Music/Twins/SONG.mp3\n",
    );

    let library = library::scan(&config, None);

    assert_eq!(
        only_playlist(&library).entries,
        [
            Entry::Track(library_file(&library, &lower)),
            Entry::Track(library_file(&library, &upper)),
            Entry::NotFound {
                written: "../Music/Twins/SONG.mp3".to_string()
            },
        ]
    );
}

#[test]
fn a_track_outside_every_folder_has_an_id_from_the_playlist_folder_that_does_not_depend_on_where_the_share_is_mounted()
 {
    let ids_at = |mount: &Path| {
        let config = share(mount);
        put(mount, "Other/x.mp3", "untagged.mp3");
        put_text(mount, "Playlists/Lists/Sibling.m3u", "../../Other/x.mp3\n");
        all_playlist_ids(&library::scan(&config, None))
    };
    let here = tempfile::tempdir().unwrap();
    let there = tempfile::tempdir().unwrap();

    let ids_here = ids_at(&here.path().join("mnt").join("share"));
    let ids_there = ids_at(&there.path().join("Volumes").join("other name"));

    assert_eq!(
        ids_here,
        [
            "playlist:Lists/Sibling.m3u",
            "playlist-track:../Other/x.mp3"
        ]
    );
    assert_eq!(ids_here, ids_there);
}
