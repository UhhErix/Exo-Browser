use std::time::{Duration, SystemTime};

use exo_import::{Browser, Source, by_last_use};

#[test]
fn the_profile_used_last_comes_first_and_one_without_files_goes_last() {
    let root = std::env::temp_dir().join(format!("exo-import-last-use-{}", std::process::id()));
    let make = |name: &str, browser: Browser, file: &str, ago: u64| {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let f = std::fs::File::create(dir.join(file)).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(ago))
            .unwrap();
        Source {
            browser,
            profile_name: "Default".into(),
            profile_dir: dir,
        }
    };
    let edge = make("edge", Browser::Edge, "History", 86_400 * 30);
    let chrome = make("chrome", Browser::Chrome, "Preferences", 60);
    let firefox = make("firefox", Browser::Firefox, "places.sqlite", 3_600);
    let gone = Source {
        browser: Browser::Brave,
        profile_name: "Default".into(),
        profile_dir: root.join("gone"),
    };
    let order: Vec<Browser> = by_last_use(vec![gone, edge, chrome, firefox])
        .into_iter()
        .map(|s| s.browser)
        .collect();
    assert_eq!(
        order,
        [
            Browser::Chrome,
            Browser::Firefox,
            Browser::Edge,
            Browser::Brave
        ]
    );
    std::fs::remove_dir_all(root).unwrap();
}
