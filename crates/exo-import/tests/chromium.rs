mod common;

use common::TempTree;
use exo_import::{Bookmark, Browser, Roots, Source, bookmarks, detect, history};
use rusqlite::{Connection, params};

const CHROME_EPOCH_MICROS: i64 = 11_644_473_600 * 1_000_000;

fn chrome_micros(unix_secs: i64) -> i64 {
    CHROME_EPOCH_MICROS + unix_secs * 1_000_000
}

fn make_history(path: &std::path::Path) {
    let conn = Connection::open(path).expect("open fixture history");
    conn.execute_batch(
        "CREATE TABLE urls (
            id INTEGER PRIMARY KEY,
            url TEXT NOT NULL,
            title TEXT,
            visit_count INTEGER NOT NULL DEFAULT 0,
            last_visit_time INTEGER NOT NULL DEFAULT 0
        );",
    )
    .expect("create urls table");
    let rows: [(&str, &str, i64, i64); 5] = [
        ("https://example.com/", "Example", 4, chrome_micros(1_700_000_100)),
        ("http://plain.example/", "Plain", 1, chrome_micros(1_700_000_050)),
        ("chrome://settings/", "Settings", 9, chrome_micros(1_700_000_200)),
        ("ftp://files.example/", "FTP", 2, chrome_micros(1_700_000_150)),
        ("https://newest.example/", "Newest", 7, chrome_micros(1_700_000_300)),
    ];
    for (url, title, visits, time) in rows {
        conn.execute(
            "INSERT INTO urls (url, title, visit_count, last_visit_time) VALUES (?1, ?2, ?3, ?4)",
            params![url, title, visits, time],
        )
        .expect("insert history row");
    }
}

#[test]
fn chromium_detect_bookmarks_and_history() {
    let tree = TempTree::new("chromium");
    let user_data = tree.mkdir("local/Google/Chrome/User Data");

    tree.write(
        "local/Google/Chrome/User Data/Local State",
        r#"{"profile":{"info_cache":{"Default":{"name":"Person 1"},"Profile 1":{"name":"Work"}}}}"#,
    );
    tree.write(
        "local/Google/Chrome/User Data/Default/Bookmarks",
        r##"{
          "roots": {
            "bookmark_bar": {
              "type": "folder",
              "name": "Bookmarks bar",
              "children": [
                {
                  "type": "url",
                  "name": "Example",
                  "url": "https://example.com/",
                  "date_added": "13344473600000000"
                },
                {
                  "type": "folder",
                  "name": "Dev",
                  "children": [
                    {
                      "type": "url",
                      "name": "Rust",
                      "url": "https://www.rust-lang.org/"
                    }
                  ]
                }
              ]
            },
            "other": {
              "type": "folder",
              "name": "Other bookmarks",
              "children": [
                {
                  "type": "url",
                  "name": "Other",
                  "url": "https://other.example/",
                  "date_added": "0"
                }
              ]
            },
            "synced": {
              "type": "folder",
              "name": "Mobile bookmarks",
              "children": []
            }
          }
        }"##,
    );
    tree.write(
        "local/Google/Chrome/User Data/Profile 1/Bookmarks",
        r##"{
          "roots": {
            "bookmark_bar": {
              "type": "folder",
              "name": "Bookmarks bar",
              "children": [
                {
                  "type": "url",
                  "name": "Work",
                  "url": "https://work.example/",
                  "date_added": "13344473600000000"
                }
              ]
            }
          }
        }"##,
    );
    make_history(&tree.sqlite("local/Google/Chrome/User Data/Default/History"));

    let roots = Roots {
        local_app_data: tree.path("local"),
        app_data: tree.path("roaming"),
    };
    let sources = detect(&roots);
    assert_eq!(sources.len(), 2);
    assert_eq!(sources[0].browser, Browser::Chrome);
    assert_eq!(sources[0].profile_name, "Person 1");
    assert_eq!(sources[0].profile_dir, user_data.join("Default"));
    assert_eq!(sources[1].browser, Browser::Chrome);
    assert_eq!(sources[1].profile_name, "Work");
    assert_eq!(sources[1].profile_dir, user_data.join("Profile 1"));

    let bm = bookmarks(&sources[0]).expect("read bookmarks");
    assert_eq!(bm.len(), 3);
    assert_eq!(
        bm[0],
        Bookmark {
            title: "Example".to_string(),
            url: "https://example.com/".to_string(),
            folder: vec!["Bookmarks bar".to_string()],
            added_unix: Some(1_700_000_000),
        }
    );
    assert_eq!(
        bm[1],
        Bookmark {
            title: "Rust".to_string(),
            url: "https://www.rust-lang.org/".to_string(),
            folder: vec!["Bookmarks bar".to_string(), "Dev".to_string()],
            added_unix: None,
        }
    );
    assert_eq!(
        bm[2],
        Bookmark {
            title: "Other".to_string(),
            url: "https://other.example/".to_string(),
            folder: vec!["Other bookmarks".to_string()],
            added_unix: None,
        }
    );

    let work_bm = bookmarks(&sources[1]).expect("read work bookmarks");
    assert_eq!(work_bm.len(), 1);
    assert_eq!(work_bm[0].title, "Work");
    assert_eq!(work_bm[0].folder, vec!["Bookmarks bar".to_string()]);

    let h = history(&sources[0], 10).expect("read history");
    assert_eq!(h.len(), 3);
    assert_eq!(h[0].url, "https://newest.example/");
    assert_eq!(h[0].title, "Newest");
    assert_eq!(h[0].visits, 7);
    assert_eq!(h[0].last_visit_unix, 1_700_000_300);
    assert_eq!(h[1].url, "https://example.com/");
    assert_eq!(h[1].visits, 4);
    assert_eq!(h[1].last_visit_unix, 1_700_000_100);
    assert_eq!(h[2].url, "http://plain.example/");

    let limited = history(&sources[0], 1).expect("read limited history");
    assert_eq!(limited.len(), 1);
    assert_eq!(limited[0].url, "https://newest.example/");

    let none = history(&sources[0], 0).expect("read empty history");
    assert!(none.is_empty());

    // Profile 1 has no History file.
    assert!(history(&sources[1], 10).is_err());
}

#[test]
fn chromium_fallback_profiles_and_opera() {
    let tree = TempTree::new("chromium-fallback");
    let edge = tree.mkdir("local/Microsoft/Edge/User Data");
    tree.write(
        "local/Microsoft/Edge/User Data/Default/Bookmarks",
        r#"{"roots":{}}"#,
    );
    tree.write(
        "local/Microsoft/Edge/User Data/Profile 2/Bookmarks",
        r#"{"roots":{}}"#,
    );
    tree.mkdir("local/Microsoft/Edge/User Data/Profile 3");
    tree.write(
        "roaming/Opera Software/Opera Stable/Bookmarks",
        r#"{"roots":{}}"#,
    );

    let roots = Roots {
        local_app_data: tree.path("local"),
        app_data: tree.path("roaming"),
    };
    let sources = detect(&roots);

    let edge_sources: Vec<&Source> = sources
        .iter()
        .filter(|s| s.browser == Browser::Edge)
        .collect();
    assert_eq!(edge_sources.len(), 2);
    assert_eq!(edge_sources[0].profile_name, "Default");
    assert_eq!(edge_sources[0].profile_dir, edge.join("Default"));
    assert_eq!(edge_sources[1].profile_name, "Profile 2");
    assert_eq!(edge_sources[1].profile_dir, edge.join("Profile 2"));

    let opera_sources: Vec<&Source> = sources
        .iter()
        .filter(|s| s.browser == Browser::Opera)
        .collect();
    assert_eq!(opera_sources.len(), 1);
    assert_eq!(opera_sources[0].profile_name, "Opera Stable");
    assert_eq!(
        opera_sources[0].profile_dir,
        tree.path("roaming/Opera Software/Opera Stable")
    );
    assert!(bookmarks(opera_sources[0]).expect("opera bookmarks").is_empty());
}