mod common;

use common::TempTree;
use exo_import::{Bookmark, Browser, Roots, bookmarks, detect, history};
use rusqlite::Connection;
use std::path::Path;

fn create_places(path: &Path, with_data: bool) {
    let conn = Connection::open(path).expect("open fixture places");
    conn.execute_batch(
        "CREATE TABLE moz_places (
            id INTEGER PRIMARY KEY,
            url TEXT,
            title TEXT,
            visit_count INTEGER DEFAULT 0,
            last_visit_date INTEGER
        );
        CREATE TABLE moz_bookmarks (
            id INTEGER PRIMARY KEY,
            type INTEGER,
            fk INTEGER,
            parent INTEGER,
            position INTEGER,
            title TEXT,
            dateAdded INTEGER,
            guid TEXT
        );",
    )
    .expect("create places tables");
    if !with_data {
        return;
    }
    conn.execute_batch(
        "INSERT INTO moz_places (id, url, title, visit_count, last_visit_date) VALUES
            (1, 'https://example.com/', 'Example', 5, 1700000000000000),
            (2, 'https://www.rust-lang.org/', 'Rust', 2, 1700000100000000),
            (3, 'http://other.example/', 'Other', 1, 1700000050000000),
            (4, 'https://mobile.example/', 'Mobile', 3, 1700000200000000),
            (5, 'place:sort=8&maxResults=10', 'Recent', 9, 1700000300000000),
            (6, 'about:blank', 'Blank', 1, 1700000150000000);
         INSERT INTO moz_bookmarks (id, type, fk, parent, position, title, dateAdded, guid) VALUES
            (1, 2, NULL, 0, 0, NULL, NULL, 'root________'),
            (2, 2, NULL, 1, 0, 'Bookmarks Menu', NULL, 'menu________'),
            (3, 2, NULL, 1, 1, 'Bookmarks Toolbar', NULL, 'toolbar_____'),
            (4, 2, NULL, 1, 2, 'Tags', NULL, 'tags________'),
            (5, 2, NULL, 1, 3, 'Other Bookmarks', NULL, 'unfiled_____'),
            (6, 2, NULL, 1, 4, 'Mobile Bookmarks', NULL, 'mobile______'),
            (7, 2, NULL, 3, 1, 'Dev', NULL, 'folder-dev01'),
            (8, 1, 1, 3, 0, 'Example', 1700000000000000, 'bm-example01'),
            (9, 1, 2, 7, 0, 'Rust', 1700000100000000, 'bm-rust00001'),
            (10, 1, 3, 5, 0, 'Other', NULL, 'bm-other0001'),
            (11, 1, 4, 6, 0, 'Mobile', 1700000200000000, 'bm-mobile001'),
            (12, 1, 1, 4, 0, 'Example', 1700000000000000, 'bm-tag000001');",
    )
    .expect("insert places rows");
}

#[test]
fn firefox_detect_bookmarks_and_history() {
    let tree = TempTree::new("firefox");
    let root = tree.path("roaming/Mozilla/Firefox");
    let rel_dir = root.join("Profiles").join("abcd.default-release");
    std::fs::create_dir_all(&rel_dir).expect("create relative profile dir");
    let abs_dir = tree.path("roaming/Other/abs.profile");
    std::fs::create_dir_all(&abs_dir).expect("create absolute profile dir");

    let ini = format!(
        "[General]\nStartWithLastProfile=1\n\n[Profile0]\nName=default-release\nIsRelative=1\nPath=Profiles/abcd.default-release\nDefault=1\n\n[Profile1]\nName=Absolute Work\nIsRelative=0\nPath={}\n\n[Profile2]\nName=Gone\nIsRelative=1\nPath=Profiles/missing\n",
        abs_dir.display()
    );
    tree.write("roaming/Mozilla/Firefox/profiles.ini", &ini);
    create_places(&rel_dir.join("places.sqlite"), true);
    create_places(&abs_dir.join("places.sqlite"), false);

    let roots = Roots {
        local_app_data: tree.path("local"),
        app_data: tree.path("roaming"),
    };
    let sources = detect(&roots);
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].browser, Browser::Firefox);
    assert_eq!(sources[0].profile_name, "default-release");
    assert_eq!(sources[0].profile_dir, rel_dir);
    assert_eq!(sources[1].browser, Browser::Firefox);
    assert_eq!(sources[1].profile_name, "Absolute Work");
    assert_eq!(sources[1].profile_dir, abs_dir);

    let bm = bookmarks(&sources[0]).expect("read firefox bookmarks");
    assert_eq!(
        bm,
        vec![
            Bookmark {
                title: "Example".to_string(),
                url: "https://example.com/".to_string(),
                folder: vec!["Bookmarks Toolbar".to_string()],
                added_unix: Some(1_700_000_000),
            },
            Bookmark {
                title: "Rust".to_string(),
                url: "https://www.rust-lang.org/".to_string(),
                folder: vec!["Bookmarks Toolbar".to_string(), "Dev".to_string()],
                added_unix: Some(1_700_000_100),
            },
            Bookmark {
                title: "Other".to_string(),
                url: "http://other.example/".to_string(),
                folder: vec!["Other Bookmarks".to_string()],
                added_unix: None,
            },
            Bookmark {
                title: "Mobile".to_string(),
                url: "https://mobile.example/".to_string(),
                folder: vec!["Mobile Bookmarks".to_string()],
                added_unix: Some(1_700_000_200),
            },
        ]
    );

    let h = history(&sources[0], 10).expect("read firefox history");
    assert_eq!(h.len(), 4);
    assert_eq!(h[0].url, "https://mobile.example/");
    assert_eq!(h[0].last_visit_unix, 1_700_000_200);
    assert_eq!(h[1].url, "https://www.rust-lang.org/");
    assert_eq!(h[1].visits, 2);
    assert_eq!(h[1].last_visit_unix, 1_700_000_100);
    assert_eq!(h[2].url, "http://other.example/");
    assert_eq!(h[2].last_visit_unix, 1_700_000_050);
    assert_eq!(h[3].url, "https://example.com/");
    assert_eq!(h[3].visits, 5);
    assert_eq!(h[3].last_visit_unix, 1_700_000_000);

    let limited = history(&sources[0], 2).expect("read limited firefox history");
    assert_eq!(limited.len(), 2);
    assert_eq!(limited[0].url, "https://mobile.example/");
    assert_eq!(limited[1].url, "https://www.rust-lang.org/");

    assert!(bookmarks(&sources[1]).expect("empty bookmarks").is_empty());
    assert!(history(&sources[1], 10).expect("empty history").is_empty());
}