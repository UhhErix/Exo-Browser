//! Repeatable local workload for address and command search. Run with `seed DIR`
//! once (a new directory), then `run DIR` for each build being compared. Both
//! builds must print the same fingerprint of ranked results and completions.
use exo_import::{Bookmark, Visit};
use exo_store::Store;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::time::Instant;

fn seed(dir: &Path) {
    std::fs::create_dir(dir).expect("the fixture needs its own new directory");
    let mut store = Store::open(dir).unwrap();
    let visits: Vec<_> = (0..50_000)
        .map(|i| Visit {
            url: format!("https://site{}.example/article/{i}", i % 5000),
            title: format!("Reference page {i} about topic{}", i % 97),
            visits: 1 + i % 17,
            last_visit_unix: 1_700_000_000 + i64::from(i),
        })
        .collect();
    assert_eq!(store.import_history(&visits), visits.len());
    let bookmarks: Vec<_> = (0..20_000)
        .map(|i| Bookmark {
            url: if i % 2 == 0 {
                visits[i].url.clone()
            } else {
                format!("https://notes.example/folder/{i}")
            },
            title: format!("Reading list {i}, chapter {}", i % 177),
            folder: vec![format!("Shelf {}", i % 50)],
            added_unix: Some(1_700_000_000 + i as i64),
        })
        .collect();
    assert_eq!(store.import_bookmarks("Fixture", &bookmarks), bookmarks.len());
    std::fs::write(dir.join("suggestions.fixture"), b"1").unwrap();
}

fn run(dir: &Path) {
    assert_eq!(std::fs::read(dir.join("suggestions.fixture")).unwrap(), b"1");
    let store = Store::open(dir).unwrap();
    let mut fingerprint = DefaultHasher::new();
    let start = Instant::now();
    let mut calls = 0;
    for _ in 0..6 {
        for query in [
            "s", "si", "site1", "site12", "site123", "site123.example/a",
            "reading", "chapter 17", "list 19433", "topic96", "reference page",
            "notes.example/folder/191", "absent", "site0000", "entirely absent",
        ] {
            let hits = store.suggest(query, 10);
            if matches!(query, "site123" | "reading" | "list 19433") {
                assert!(!hits.is_empty());
            }
            serde_json::to_vec(&hits).unwrap().hash(&mut fingerprint);
            calls += 1;
        }
    }
    let micros = start.elapsed().as_secs_f64() * 1e6 / f64::from(calls);
    println!("{calls} queries, fingerprint {:016x}", fingerprint.finish());
    println!("strobe:metric query_us={micros:.3}");
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let cmd = args.next().unwrap();
    let dir = args.next().unwrap();
    match cmd.to_str() {
        Some("seed") => seed(Path::new(&dir)),
        Some("run") => run(Path::new(&dir)),
        _ => panic!("expected seed DIR or run DIR"),
    }
}
