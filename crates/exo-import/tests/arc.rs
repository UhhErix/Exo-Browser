mod common;

use common::TempTree;
use exo_import::{ArcSpace, Browser, Item, Source, arc_sidebar, detect};
use std::fs;

fn arc_fixture_source(tree: &TempTree) -> Source {
    let profile_dir = tree.mkdir("arc-profile");
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("arc_sidebar.json");
    fs::copy(&fixture, profile_dir.join("StorableSidebar.json")).expect("copy arc fixture");
    Source {
        browser: Browser::Arc,
        profile_name: "Arc".to_string(),
        profile_dir,
    }
}

#[test]
fn arc_sidebar_fixture_tree() {
    let tree = TempTree::new("arc");
    let src = arc_fixture_source(&tree);
    let spaces = arc_sidebar(&src).expect("parse arc sidebar");
    assert_eq!(
        spaces,
        vec![
            ArcSpace {
                title: "Work".to_string(),
                color: Some("#FF3366".to_string()),
                pinned: vec![
                    Item::Link {
                        title: "Docs".to_string(),
                        url: "https://docs.example.com/".to_string(),
                    },
                    Item::Folder {
                        title: "Development".to_string(),
                        children: vec![
                            Item::Link {
                                title: "GitHub".to_string(),
                                url: "https://github.com/".to_string(),
                            },
                            Item::Folder {
                                title: "Rust".to_string(),
                                children: vec![Item::Link {
                                    title: "crates.io: Rust Package Registry".to_string(),
                                    url: "https://crates.io/".to_string(),
                                }],
                            },
                        ],
                    },
                ],
                favorites: false,
            },
            ArcSpace {
                title: "Play".to_string(),
                color: None,
                pinned: vec![Item::Link {
                    title: "https://game.example.com/play".to_string(),
                    url: "https://game.example.com/play".to_string(),
                }],
                favorites: false,
            },
            ArcSpace {
                title: "Favorites".to_string(),
                color: None,
                pinned: vec![
                    Item::Link {
                        title: "GitHub".to_string(),
                        url: "https://github.com/".to_string(),
                    },
                    Item::Link {
                        title: "News".to_string(),
                        url: "https://news.example.com/".to_string(),
                    },
                ],
                favorites: true,
            },
        ]
    );
}

#[test]
fn arc_accepts_object_arrays() {
    let tree = TempTree::new("arc-objects");
    let profile_dir = tree.mkdir("arc-profile");
    tree.write(
        "arc-profile/StorableSidebar.json",
        r#"{
          "sidebar": {
            "containers": [
              {
                "spaces": [
                  {
                    "id": "s1",
                    "title": "Solo",
                    "containerIDs": ["pinned", "pin1"]
                  }
                ],
                "items": [
                  {
                    "id": "pin1",
                    "data": { "itemContainer": { "containerType": { "pinned": {} } } },
                    "childrenIds": ["l1"]
                  },
                  {
                    "id": "l1",
                    "parentID": "pin1",
                    "data": { "tab": { "savedURL": "https://solo.example/", "savedTitle": "Solo Tab" } }
                  }
                ]
              }
            ]
          }
        }"#,
    );
    let src = Source {
        browser: Browser::Arc,
        profile_name: "Arc".to_string(),
        profile_dir,
    };
    let spaces = arc_sidebar(&src).expect("parse object arrays");
    assert_eq!(
        spaces,
        vec![ArcSpace {
            title: "Solo".to_string(),
            color: None,
            pinned: vec![Item::Link {
                title: "Solo Tab".to_string(),
                url: "https://solo.example/".to_string(),
            }],
            favorites: false,
        }]
    );
}

#[test]
fn arc_detection_and_rejects_non_arc() {
    let tree = TempTree::new("arc-detect");
    let arc_dir = tree.mkdir(
        "local/Packages/TheBrowserCompany.Arc_8wekyb3d8bbwe/LocalCache/Local/Arc",
    );
    fs::write(arc_dir.join("StorableSidebar.json"), r#"{"sidebar":{"containers":[]}}"#)
        .expect("write sidebar");
    let roots = exo_import::Roots {
        local_app_data: tree.path("local"),
        app_data: tree.path("roaming"),
    };
    let sources = detect(&roots);
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].browser, Browser::Arc);
    assert_eq!(sources[0].profile_dir, arc_dir);

    let chrome = Source {
        browser: Browser::Chrome,
        profile_name: "Default".to_string(),
        profile_dir: tree.path("local/Google/Chrome/User Data/Default"),
    };
    assert!(arc_sidebar(&chrome).is_err());
}

#[test]
fn arc_source_reads_its_chromium_profile_and_finds_the_sidebar_above_it() {
    let tree = TempTree::new("arc-chromium");
    let arc_dir = tree.mkdir(
        "local/Packages/TheBrowserCompany.Arc_8wekyb3d8bbwe/LocalCache/Local/Arc",
    );
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("arc_sidebar.json");
    fs::copy(&fixture, arc_dir.join("StorableSidebar.json")).expect("copy arc fixture");
    let default = tree.mkdir(
        "local/Packages/TheBrowserCompany.Arc_8wekyb3d8bbwe/LocalCache/Local/Arc/User Data/Default",
    );
    fs::write(
        default.join("Bookmarks"),
        r#"{"roots":{"bookmark_bar":{"type":"folder","name":"Bar","children":[{"type":"url","name":"A","url":"https://a.test/"}]}}}"#,
    )
    .expect("write bookmarks");
    let db = rusqlite::Connection::open(default.join("History")).unwrap();
    db.execute_batch(
        "CREATE TABLE urls(url TEXT, title TEXT, visit_count INTEGER, last_visit_time INTEGER);
         INSERT INTO urls VALUES ('https://a.test/', 'A', 4, 13344473600000000);",
    )
    .unwrap();
    drop(db);
    let roots = exo_import::Roots {
        local_app_data: tree.path("local"),
        app_data: tree.path("roaming"),
    };
    let sources = detect(&roots);
    assert_eq!(sources.len(), 1);
    assert_eq!(sources[0].profile_dir, default);
    let history = exo_import::history(&sources[0], 10).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].last_visit_unix, 1_700_000_000);
    assert_eq!(history[0].visits, 4);
    assert!(!arc_sidebar(&sources[0]).expect("sidebar above the profile").is_empty());
    let marks = exo_import::bookmarks(&sources[0]).expect("Arc's own bookmarks");
    assert!(format!("{marks:?}").contains("https://a.test/"));
}

#[test]
fn map_container_ids_and_parent_links_keep_nested_pins_in_order() {
    let tree = TempTree::new("arc-nested");
    let src = arc_fixture_source(&tree);
    fs::write(
        src.profile_dir.join("StorableSidebar.json"),
        r#"{"containers":[{
          "spaces":[{"title":"Work","containerIDs":{"pinned":"p"}}],
          "items":[
            {"id":"folder","parentID":"p","data":{"list":{}},"childrenIDs":["b","folder"]},
            {"id":"a","parentID":"folder","data":{"tab":{"savedURL":"https://a.test/"}}},
            {"id":"b","parentID":"folder","data":{"tab":{"savedURL":"https://b.test/"}}}
          ]}]}"#,
    )
    .unwrap();
    let spaces = arc_sidebar(&src).unwrap();
    let [Item::Folder { children, .. }] = &spaces[0].pinned[..] else {
        panic!("expected a single folder");
    };
    assert_eq!(children.len(), 2);
    assert!(matches!(&children[0], Item::Link { url, .. } if url == "https://b.test/"));
    assert!(matches!(&children[1], Item::Link { url, .. } if url == "https://a.test/"));
    fs::write(
        src.profile_dir.join("StorableSidebar.json"),
        r#"{"containers":[{"spaces":[],"items":null}]}"#,
    )
    .unwrap();
    assert!(arc_sidebar(&src).is_err());
}

#[test]
fn explicit_folder_membership_wins_over_a_stale_parent_in_another_space() {
    let tree = TempTree::new("arc-parent");
    let src = arc_fixture_source(&tree);
    fs::write(
        src.profile_dir.join("StorableSidebar.json"),
        r#"{"containers":[{
          "spaces":[{"title":"One","containerIDs":{"pinned":"p"}},
                    {"title":"Two","containerIDs":{"pinned":"q"}}],
          "items":[
            {"id":"p","childrenIds":["old"]},
            {"id":"old","data":{"list":{}}},
            {"id":"new","parentID":"q","data":{"list":{}},"childrenIDs":["a"]},
            {"id":"a","parentID":"old","data":{"tab":{"savedURL":"https://a.test/"}}}
          ]}]}"#,
    )
    .unwrap();
    let spaces = arc_sidebar(&src).unwrap();
    assert!(!format!("{:?}", spaces[0].pinned).contains("https://a.test/"));
    assert!(format!("{:?}", spaces[1].pinned).contains("https://a.test/"));
}
