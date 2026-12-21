use super::*;
use exo_import::{Bookmark, Visit};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "exo-store-test-{}-{}-{}",
        std::process::id(),
        tag,
        n
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn folders(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

#[test]
fn visit_counting_and_title_updates() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    s.record_visit("https://example.com/", "Example", now - 100);
    s.record_visit("https://example.com/", "", now - 50);
    s.record_visit("https://example.com/", "New Title", now);
    let h = s.history("", 10, None);
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].visit_count, 3);
    assert_eq!(h[0].title, "New Title");
    assert_eq!(h[0].last_visit_unix, now);

    s.set_title("https://example.com/", "Set Title");
    assert_eq!(s.history("", 10, None)[0].title, "Set Title");
    s.set_title("https://example.com/", "");
    assert_eq!(s.history("", 10, None)[0].title, "Set Title");
}

#[test]
fn ignored_schemes_and_long_urls() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    s.record_visit("about:blank", "Blank", now);
    s.record_visit("data:text/html,hi", "Data", now);
    s.record_visit("javascript:alert(1)", "JS", now);
    s.record_visit("ftp://example.com/", "FTP", now);
    s.record_visit("exo://settings", "Settings", now);
    s.record_visit("", "Empty", now);
    let long = format!("https://example.com/{}", "a".repeat(5000));
    s.record_visit(&long, "Long", now);
    assert!(s.history("", 10, None).is_empty());
    assert!(s.suggest("about", 10).is_empty());

    s.record_visit("http://ok.test/", "OK", now);
    let h = s.history("", 10, None);
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].url, "http://ok.test/");
}

#[test]
fn history_query_multiword_and_before() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    s.record_visit("https://github.com/exo/browser", "Exo Browser Repo", now - 200);
    s.record_visit("https://rust-lang.org/", "Rust Programming Language", now - 100);
    s.record_visit("https://example.com/exo", "Exo News", now);

    let all = s.history("", 10, None);
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].url, "https://example.com/exo");

    let r = s.history("exo browser", 10, None);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].url, "https://github.com/exo/browser");

    // Words can match across url and title; case-insensitive.
    let r = s.history("GITHUB repo", 10, None);
    assert_eq!(r.len(), 1);
    let r = s.history("RUST", 10, None);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].url, "https://rust-lang.org/");

    let before = s.history("", 10, Some(now - 50));
    assert_eq!(before.len(), 2);
    assert!(before.iter().all(|e| e.last_visit_unix < now - 50));

    assert_eq!(s.history("", 2, None).len(), 2);
}

#[test]
fn forget_operations() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    s.record_visit("https://old.test/", "Old", now - 7200);
    s.record_visit("https://mid.test/", "Mid", now - 1800);
    s.record_visit("https://new.test/", "New", now - 60);

    s.forget_since(now - 3600).unwrap();
    let h = s.history("", 10, None);
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].url, "https://old.test/");

    s.record_visit("https://mid.test/", "Mid", now - 1800);
    s.forget_url("https://old.test/").unwrap();
    let h = s.history("", 10, None);
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].url, "https://mid.test/");
    assert!(s.suggest("old", 10).is_empty());
    assert!(s.suggest("mid", 10).iter().any(|x| x.url.contains("mid.test")));

    s.forget_all_history().unwrap();
    assert!(s.history("", 10, None).is_empty());
    assert!(s.suggest("mid", 10).is_empty());
}

#[test]
fn suggest_host_prefix_beats_title_and_completes_inline() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    s.record_visit("https://github.com/", "GitHub", now);
    // Title matches but is a plain other host.
    for i in 0..5 {
        s.record_visit(&format!("https://other.test/{i}"), "GitHub guide", now);
    }
    let out = s.suggest("gith", 10);
    assert!(!out.is_empty());
    assert_eq!(out[0].url, "https://github.com/");
    assert_eq!(out[0].kind, SuggestionKind::Host);
    assert_eq!(out[0].inline_completion.as_deref(), Some("ub.com"));

    // URL prefix match after scheme.
    s.record_visit("https://github.com/exo/issues", "Issues", now);
    let out = s.suggest("github.com/exo", 10);
    let url_hit = out
        .iter()
        .find(|x| x.url == "https://github.com/exo/issues")
        .expect("url prefix suggestion");
    assert_eq!(url_hit.inline_completion.as_deref(), Some("/issues"));
    assert_eq!(url_hit.kind, SuggestionKind::History);
}

#[test]
fn suggest_typed_boost() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    s.record_visit("https://alpha.test/a", "A", now);
    s.record_visit("https://alpha.test/b", "B", now);
    let first = s.suggest("alpha.test/", 10);
    let score_a = first.iter().find(|x| x.url.ends_with("/a")).unwrap().score;
    let score_b = first.iter().find(|x| x.url.ends_with("/b")).unwrap().score;
    assert!((score_a - score_b).abs() < 1e-6);

    s.mark_typed("https://alpha.test/b");
    let second = s.suggest("alpha.test/", 10);
    assert_eq!(second[0].url, "https://alpha.test/b");
    assert!(second[0].score > score_a);
}

#[test]
fn suggest_recency_buckets() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    s.record_visit("https://rec.test/recent", "Recent", now - DAY);
    s.record_visit("https://rec.test/week", "Week", now - 5 * DAY);
    s.record_visit("https://rec.test/month", "Month", now - 20 * DAY);
    s.record_visit("https://rec.test/quarter", "Quarter", now - 60 * DAY);
    s.record_visit("https://rec.test/ancient", "Ancient", now - 200 * DAY);

    let out = s.suggest("rec.test/", 10);
    let score = |path: &str| {
        out.iter()
            .find(|x| x.url.ends_with(path))
            .unwrap_or_else(|| panic!("missing {path}"))
            .score
    };
    let recent = score("/recent");
    let week = score("/week");
    let month = score("/month");
    let quarter = score("/quarter");
    let ancient = score("/ancient");
    assert!(recent > week && week > month && month > quarter && quarter > ancient);
    // All are URL prefix matches, so ratios are the bucket weights.
    assert!((recent / week - 100.0 / 70.0).abs() < 0.01);
    assert!((week / month - 70.0 / 50.0).abs() < 0.01);
    assert!((month / quarter - 50.0 / 30.0).abs() < 0.01);
    assert!((quarter / ancient - 30.0 / 10.0).abs() < 0.01);
    // Order best first.
    assert_eq!(out[0].url, "https://rec.test/recent");
}

#[test]
fn suggest_www_insensitive_host_completion() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    s.record_visit("https://www.github.com/foo", "GitHub Foo", now);

    let out = s.suggest("gith", 10);
    let host = out.iter().find(|x| x.kind == SuggestionKind::Host).unwrap();
    assert_eq!(host.url, "https://www.github.com/");
    assert_eq!(host.inline_completion.as_deref(), Some("ub.com"));

    let out = s.suggest("www.git", 10);
    let host = out.iter().find(|x| x.kind == SuggestionKind::Host).unwrap();
    assert_eq!(host.inline_completion.as_deref(), Some("hub.com"));

    let out = s.suggest("GITH", 10);
    assert!(out.iter().any(|x| x.inline_completion.as_deref() == Some("ub.com")));
}

#[test]
fn suggest_dedupe_and_title_rank() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    // URL prefix match
    s.record_visit("https://pro.example/", "Something Else", now);
    // Title word-prefix match with same frecency
    s.record_visit("https://rust-lang.org/", "Rust Programming Guide", now);

    let out = s.suggest("pro", 10);
    let pos = |url: &str| out.iter().position(|x| x.url == url).unwrap();
    assert!(pos("https://pro.example/") < pos("https://rust-lang.org/"));

    // Word-prefix only, not arbitrary substring.
    assert!(s.suggest("gramming", 10).is_empty());
    assert!(s.suggest("prog", 10).iter().any(|x| x.url == "https://rust-lang.org/"));

    // Bookmark + history + host all for one URL dedupe to a single suggestion.
    let mut s = Store::open_in_memory();
    s.record_visit("https://github.com/", "GitHub", now);
    s.add_bookmark("https://github.com/", "GitHub", &folders(&["Dev"]));
    let out = s.suggest("gith", 10);
    let count = out.iter().filter(|x| x.url == "https://github.com/").count();
    assert_eq!(count, 1);
    let mut urls: Vec<&str> = out.iter().map(|x| x.url.as_str()).collect();
    urls.sort();
    urls.dedup();
    assert_eq!(urls.len(), out.len());
    assert!(out[0].score > 0.0);

    // Bookmark boost: same frecency, bookmarked wins.
    let mut s = Store::open_in_memory();
    s.record_visit("https://book.test/a", "A", now);
    s.record_visit("https://book.test/b", "B", now);
    s.add_bookmark("https://book.test/b", "B", &folders(&["Dev"]));
    let out = s.suggest("book.test/", 10);
    assert_eq!(out[0].url, "https://book.test/b");
    assert_eq!(out[0].kind, SuggestionKind::Bookmark);

    // Empty typed and limit behaviour.
    assert!(s.suggest("   ", 10).is_empty());
    assert_eq!(s.suggest("book.test/", 1).len(), 1);
    assert!(s.suggest("book.test/", 0).is_empty());
}

#[test]
fn suggest_speed_on_50k_rows() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    {
        let tx = s.conn.transaction().unwrap();
        {
            let mut hist = tx
                .prepare(
                    "INSERT INTO history(url, url_lower, host, title, visit_count, last_visit, typed)
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, 0)",
                )
                .unwrap();
            let mut host = tx
                .prepare(
                    "INSERT INTO hosts(host, url, title, visit_count, last_visit, typed)
                     VALUES(?1, ?2, ?3, ?4, ?5, 0)
                     ON CONFLICT(host) DO UPDATE SET visit_count = hosts.visit_count + 1",
                )
                .unwrap();
            let mut term = tx
                .prepare("INSERT OR IGNORE INTO terms(word, url) VALUES(?1, ?2)")
                .unwrap();
            for i in 0..50_000i64 {
                let host_name = format!("site{i}.example");
                let url = format!("https://{host_name}/page/{i}");
                let title = format!("Common title page{i} topic{}", i % 97);
                let last = now - (i % 200) * DAY / 2;
                hist.execute(params![
                    &url,
                    &url.to_lowercase(),
                    &host_name,
                    &title,
                    1 + (i % 7),
                    last
                ])
                .unwrap();
                host.execute(params![&host_name, &url, &title, 1 + (i % 7), last])
                    .unwrap();
                for w in title_words(&title) {
                    term.execute(params![w, &url]).unwrap();
                }
            }
        }
        tx.commit().unwrap();
    }

    // Warm up statement cache.
    let _ = s.suggest("site12", 10);
    let start = std::time::Instant::now();
    let calls = 100;
    for i in 0..calls {
        let q = if i % 2 == 0 { "site12" } else { "common title" };
        let out = s.suggest(q, 10);
        assert!(!out.is_empty());
    }
    let elapsed = start.elapsed();
    let avg_ms = elapsed.as_secs_f64() * 1000.0 / calls as f64;
    println!("suggest average on 50k rows: {avg_ms:.3} ms over {calls} calls");
    assert!(avg_ms < 50.0, "suggest too slow: {avg_ms:.3} ms");
}

#[test]
fn bookmarks_order_and_is_bookmarked() {
    let mut s = Store::open_in_memory();
    let a = s.add_bookmark("https://a.test/", "A", &folders(&["Work", "Dev"]));
    let b = s.add_bookmark("https://b.test/", "B", &folders(&["Work"]));
    let c = s.add_bookmark("https://c.test/", "C", &folders(&["Work", "Dev"]));
    let d = s.add_bookmark("https://d.test/", "D", &folders(&[]));
    assert!(a > 0 && b > 0 && c > 0 && d > 0);
    assert!(s.is_bookmarked("https://b.test/"));
    assert!(!s.is_bookmarked("https://nope.test/"));
    assert_eq!(s.add_bookmark("about:blank", "X", &[]), 0);

    let list = s.bookmarks();
    let urls: Vec<&str> = list.iter().map(|b| b.url.as_str()).collect();
    // [] < ["Work"] < ["Work","Dev"]; within ["Work","Dev"], position order a then c.
    assert_eq!(
        urls,
        vec![
            "https://d.test/",
            "https://b.test/",
            "https://a.test/",
            "https://c.test/"
        ]
    );
    assert_eq!(list[2].folder, folders(&["Work", "Dev"]));
    assert_eq!(list[3].folder, folders(&["Work", "Dev"]));
    assert!(list.iter().all(|b| b.added_unix > 0));

    s.remove_bookmark(b);
    assert!(!s.is_bookmarked("https://b.test/"));
    assert_eq!(s.bookmarks().len(), 3);
}

#[test]
fn downloads_upsert_and_order() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    let make = |id, url: &str, state, started| DownloadEntry {
        id,
        url: url.into(),
        path: "C:/Downloads/file.bin".into(),
        mime: "application/octet-stream".into(),
        total_bytes: 100,
        received_bytes: 10,
        state,
        started_unix: started,
    };
    let id1 = s.record_download(&make(0, "https://a.test/f.bin", DownloadState::InProgress, now - 100));
    let id2 = s.record_download(&make(0, "https://b.test/f.bin", DownloadState::Completed, now - 50));
    assert!(id1 > 0 && id2 > 0 && id1 != id2);

    let mut upd = make(id1, "https://a.test/f.bin", DownloadState::Completed, now - 100);
    upd.received_bytes = 100;
    assert_eq!(s.record_download(&upd), id1);
    let list = s.downloads(10);
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].url, "https://b.test/f.bin");
    assert_eq!(list[1].id, id1);
    assert_eq!(list[1].state, DownloadState::Completed);
    assert_eq!(list[1].received_bytes, 100);
    assert!(list.iter().any(|d| d.state == DownloadState::Completed));
    assert_eq!(s.downloads(1).len(), 1);

    // Insert with explicit nonzero id that does not exist yet.
    let id9 = s.record_download(&make(9, "https://c.test/f.bin", DownloadState::Cancelled, now));
    assert_eq!(id9, 9);
    assert_eq!(s.downloads(10).len(), 3);

    s.forget_download(id2);
    assert_eq!(s.downloads(10).len(), 2);
    assert!(s.downloads(10).iter().all(|d| d.id != id2));
}

#[test]
fn import_dedupe_and_merge() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    let books = vec![
        Bookmark {
            title: "Rust".into(),
            url: "https://rust-lang.org/".into(),
            folder: folders(&["Bookmarks Bar", "Lang"]),
            added_unix: Some(now - 5000),
        },
        Bookmark {
            title: "Example".into(),
            url: "https://example.com/".into(),
            folder: vec![],
            added_unix: None,
        },
        Bookmark {
            title: "Bad".into(),
            url: "javascript:void(0)".into(),
            folder: vec![],
            added_unix: None,
        },
    ];
    assert_eq!(s.import_bookmarks("Imported from Chrome", &books), 2);
    assert_eq!(s.import_bookmarks("Imported from Chrome", &books), 0);
    let list = s.bookmarks();
    assert_eq!(list.len(), 2);
    let rust = list.iter().find(|b| b.url == "https://rust-lang.org/").unwrap();
    assert_eq!(rust.folder, folders(&["Imported from Chrome", "Bookmarks Bar", "Lang"]));
    assert_eq!(rust.added_unix, now - 5000);
    assert_eq!(rust.title, "Rust");

    // A different source is not a duplicate because the folder differs.
    assert_eq!(s.import_bookmarks("Imported from Edge", &books), 2);
    assert_eq!(s.bookmarks().len(), 4);

    let mut s = Store::open_in_memory();
    s.record_visit("https://dup.test/", "Original", now - 100);
    s.record_visit("https://dup.test/", "Original", now - 50);
    s.record_visit("https://keep.test/", "Keep", now - 300);
    let visits = vec![
        Visit {
            url: "https://dup.test/".into(),
            title: "Imported Title".into(),
            visits: 5,
            last_visit_unix: now - 10,
        },
        Visit {
            url: "https://keep.test/".into(),
            title: "".into(),
            visits: 1,
            last_visit_unix: now - 400,
        },
        Visit {
            url: "https://fresh.test/".into(),
            title: "Fresh".into(),
            visits: 3,
            last_visit_unix: now - 20,
        },
        Visit {
            url: "about:blank".into(),
            title: "Skip".into(),
            visits: 1,
            last_visit_unix: now,
        },
    ];
    // Only fresh.test is new; the other two were visited already, and about:blank is skipped.
    assert_eq!(s.import_history(&visits), 1);
    let h = s.history("", 10, None);
    assert_eq!(h.len(), 3);
    let dup = h.iter().find(|e| e.url == "https://dup.test/").unwrap();
    assert_eq!(dup.visit_count, 5);
    assert_eq!(dup.last_visit_unix, now - 10);
    assert_eq!(dup.title, "Imported Title");

    // keep.test keeps higher existing count and timestamp; empty title keeps old title.
    let keep = h.iter().find(|e| e.url == "https://keep.test/").unwrap();
    assert_eq!(keep.visit_count, 1);
    assert_eq!(keep.last_visit_unix, now - 300);
    assert_eq!(keep.title, "Keep");

    // Re-import with smaller counts does not lower anything.
    let smaller = vec![Visit {
        url: "https://dup.test/".into(),
        title: "".into(),
        visits: 2,
        last_visit_unix: now - 999,
    }];
    assert_eq!(s.import_history(&smaller), 0);
    let dup = s
        .history("dup", 10, None)
        .into_iter()
        .find(|e| e.url == "https://dup.test/")
        .unwrap();
    assert_eq!(dup.visit_count, 5);
    assert_eq!(dup.last_visit_unix, now - 10);
    assert_eq!(dup.title, "Imported Title");

    // Imported history feeds suggestions and host table.
    let out = s.suggest("fresh", 10);
    assert!(out.iter().any(|x| x.url == "https://fresh.test/"));
}

#[test]
fn corrupt_file_recovery_and_persistence() {
    let dir = temp_dir("corrupt");
    let path = dir.join("exo.sqlite");
    let garbage = b"this is definitely not a sqlite database file at all........";
    std::fs::write(&path, garbage).unwrap();

    let mut s = Store::open(&dir).expect("open should recover from corruption");
    let now = now_unix();
    s.record_visit("https://recovered.test/", "Recovered", now);
    drop(s);

    let corrupt_files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("exo.sqlite.corrupt-"))
                .unwrap_or(false)
        })
        .collect();
    assert_eq!(corrupt_files.len(), 1);
    assert_eq!(std::fs::read(&corrupt_files[0]).unwrap(), garbage);
    assert!(path.exists());

    // Reopen the fresh database, data persists, user_version is set.
    let s2 = Store::open(&dir).expect("reopen");
    let h = s2.history("", 10, None);
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].url, "https://recovered.test/");
    let version: i32 = s2
        .conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, SCHEMA_VERSION);
    drop(s2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_creates_dir_and_newer_version_is_not_renamed() {
    let dir = temp_dir("newer");
    let nested = dir.join("nested").join("store");
    {
        let mut s = Store::open(&nested).expect("create nested");
        s.record_visit("https://persist.test/", "Persist", now_unix());
    }
    assert!(nested.join("exo.sqlite").exists());

    let dir2 = temp_dir("newer2");
    let path = dir2.join("exo.sqlite");
    {
        let s = Store::open(&dir2).unwrap();
        s.conn
            .pragma_update(None, "user_version", SCHEMA_VERSION + 5)
            .unwrap();
    }
    let err = Store::open(&dir2).err().expect("newer schema rejected");
    assert!(err.contains("newer"));
    assert!(path.exists());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

#[test]
fn replacing_titles_seeks_their_terms_by_url() {
    let mut s = Store::open_in_memory();
    let plan: String = s.conn.query_row(
        "EXPLAIN QUERY PLAN DELETE FROM terms WHERE url = ?1", ["https://one.test/"], |row| row.get(3),
    ).unwrap();
    assert!(plan.contains("idx_terms_url"), "{plan}");
    s.record_visit("https://one.test/", "Obsolete", now_unix());
    s.set_title("https://one.test/", "Current");
    assert!(s.suggest("obsolete", 10).is_empty());
    assert_eq!(s.suggest("current", 10)[0].title, "Current");
}

#[test]
fn substring_index_treats_syntax_as_text_and_tracks_writes() {
    let mut s = Store::open_in_memory();
    assert!(s.bookmark_index.get());
    let url = "https://papers.test/A-B/37";
    let id = s.add_bookmark(url, "Año \"Sol\" OR * ? %_ (cats) – 東京駅", &[]);
    for q in ["37", "a-b", "año", "\"sol\"", "or *", " ? %_", "(cats)", "東京駅"] {
        let matches = s.suggest(q, 10);
        assert_eq!(matches.len(), 1, "{q:?}");
        assert_eq!(matches[0].url, url);
        assert_eq!(matches[0].kind, SuggestionKind::Bookmark);
    }
    for q in ["no OR sol", "\" OR \"", "notfound*", "test\0bad"] {
        assert!(s.suggest(q, 10).is_empty(), "{q:?}");
    }
    s.conn.execute("UPDATE bookmarks SET title = 'New title' WHERE id = ?1", [id]).unwrap();
    assert!(s.suggest("cats", 1).is_empty());
    assert_eq!(s.suggest("new title", 1)[0].url, url);
    s.remove_bookmark(id);
    assert!(s.suggest("new title", 1).is_empty());
}

#[test]
fn existing_bookmarks_are_indexed_once_and_duplicates_keep_the_boost() {
    let conn = Connection::open_in_memory().unwrap();
    migrate(&conn).unwrap();
    let mut s = Store { conn, identity: Default::default(), bookmark_index: Cell::new(false), history_logins: Default::default(), aliases: HashMap::new(), bookmark_urls: Default::default(), has_http_history: Cell::new(None), suggest_cache: RefCell::new(None) };
    let first = s.add_bookmark("https://example.test/path", "Special guide", &[]);
    let other = s.add_bookmark("https://example.test/path", "Special guide", &folders(&["More"]));
    s.record_visit("https://example.test/path", "An article", now_unix());
    let before = s.suggest("guide", 10);
    assert_eq!(before.len(), 1);
    let mut s = Store::with_index(s.conn);
    assert!(s.bookmark_index.get());
    assert_eq!(s.suggest("guide", 10), before);
    index_bookmarks(&s.conn).unwrap();
    s.remove_bookmark(first);
    assert_eq!(s.suggest("article", 1)[0].kind, SuggestionKind::Bookmark);
    assert_eq!(s.suggest("guide", 10), before);
    s.remove_bookmark(other);
    assert!(s.suggest("guide", 10).is_empty());
    assert_eq!(s.suggest("article", 1)[0].kind, SuggestionKind::History);
}

#[test]
fn time_limited_clears_remove_host_completions_and_recompute_surviving_sites() {
    let mut s = Store::open_in_memory();
    let now = now_unix();
    s.record_visit("https://mixed.test/kept", "Kept", now - 7200);
    s.record_visit("https://mixed.test/later", "Discarded", now);
    s.record_visit("https://removed.test/secret", "Discarded", now);
    s.mark_typed("https://removed.test/secret");
    s.forget_since(now - 3600).unwrap();
    assert!(s.suggest("removed", 10).is_empty());
    assert!(s.suggest("discarded", 10).is_empty());
    assert!(s.suggest("mixed", 10).iter().all(|r| r.title == "Kept"));
    s.forget_url("https://mixed.test/kept").unwrap();
    assert!(s.suggest("mixed", 10).is_empty());
}

#[test]
fn old_orphan_hosts_are_not_offered_after_an_upgrade() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(SCHEMA).unwrap();
    conn.pragma_update(None, "user_version", 1).unwrap();
    conn.execute_batch("CREATE INDEX idx_terms_url ON terms(url);").unwrap();
    conn.execute("INSERT INTO hosts VALUES('removed.test','https://removed.test/','Old',3,1,1)", []).unwrap();
    migrate(&conn).unwrap();
    let mut s = Store::with_index(conn);
    assert!(s.suggest("removed", 10).is_empty());
    s.record_visit("https://removed.test/again", "", 15);
    let row: (String, i64, i64) = s.conn.query_row(
        "SELECT title, visit_count, typed FROM hosts WHERE host='removed.test'", [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).unwrap();
    assert_eq!(row, (String::new(), 1, 0));
}

#[test]
fn a_non_database_error_must_never_rename_a_user_database() {
    let dir = temp_dir("unavailable");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("exo.sqlite");
    // A directory at the database path simulates CANTOPEN without locking a real database.
    std::fs::create_dir(&path).unwrap();
    let marker = path.join("keep");
    std::fs::write(&marker, b"unmoved").unwrap();
    assert!(Store::open(&dir).is_err());
    assert!(path.is_dir() && marker.is_file());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_missing_virtual_table_cannot_hide_history_or_block_bookmark_writes() {
    let mut s = Store::open_in_memory();
    s.record_visit("https://history.test/page", "Needle in history", now_unix());
    let id = s.add_bookmark("https://book.test/old", "Needle in bookmarks", &[]);
    s.conn.execute_batch("DROP TABLE bookmark_text").unwrap();
    let rows = s.suggest("needle", 10);
    assert!(!s.bookmark_index.get());
    assert!(rows.iter().any(|r| r.url.contains("history.test")));
    assert!(rows.iter().any(|r| r.url.contains("book.test")));
    s.remove_bookmark(id);
    let mut s = Store::with_index(s.conn);
    assert!(s.bookmark_index.get());
    assert_eq!(s.suggest("needle", 10).len(), 1);
    // Trigger failure before any search must recover too.
    s.conn.execute_batch("DROP TABLE bookmark_text").unwrap();
    assert_ne!(s.add_bookmark("https://book.test/new", "New needle", &[]), 0);
    assert_eq!(s.bookmarks().len(), 1);
    assert_eq!(s.suggest("needle", 10).len(), 2);
}

#[test]
fn failed_deletion_is_reported_and_does_not_partially_clear_history() {
    let mut s = Store::open_in_memory();
    s.record_visit("https://history.test/", "Needle", 10);
    s.conn.pragma_update(None, "query_only", true).unwrap();
    assert!(s.forget_since(1).is_err());
    assert!(s.forget_all_history().is_err());
    assert!(s.forget_url("https://history.test/").is_err());
    assert_eq!(s.suggest("needle", 1)[0].url, "https://history.test/");
}

#[test]
fn broken_shadow_table_does_not_keep_broken_triggers_installed() {
    check_broken_index("missing-shadow", "DROP TABLE bookmark_text_config;");
    check_broken_index("invalid-format", "DELETE FROM bookmark_text_config WHERE k = 'version';");
}

fn check_broken_index(name: &str, damage: &str) {
    let dir = temp_dir(name);
    {
        let mut s = Store::open(&dir).unwrap();
        s.add_bookmark("https://example.test/one", "First needle", &[]);
        s.conn.execute_batch(damage).unwrap();
    }
    {
        let mut s = Store::open(&dir).unwrap();
        assert!(!s.bookmark_index.get());
        let triggers: i64 = s.conn.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE type='trigger' AND tbl_name='bookmarks'",
            [], |row| row.get(0),
        ).unwrap();
        assert_eq!(triggers, 0);
        assert_eq!(s.suggest("needle", 10).len(), 1);
        assert_ne!(s.add_bookmark("https://example.test/two", "Second needle", &[]), 0);
    }
    let mut s = Store::open(&dir).unwrap();
    assert_eq!(s.suggest("needle", 10).len(), 2);
    let id = s.bookmarks()[0].id;
    s.remove_bookmark(id);
    assert_eq!(s.bookmarks().len(), 1);
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn embedded_logins_never_enter_new_visits_bookmarks_downloads_or_indexes() {
    let mut s = Store::open_in_memory();
    let raw = "https://user:needle@example.test/docs";
    let clean = "https://example.test/docs";
    s.record_visit(raw, raw, 1);
    s.set_title(raw, &format!("Read {raw}"));
    s.mark_typed(raw);
    let visit = Visit { url: raw.into(), title: raw.into(), visits: 3, last_visit_unix: 2 };
    assert_eq!(s.import_history(&[visit]), 0);
    s.add_bookmark(raw, raw, &[]);
    let mark = Bookmark { url: raw.into(), title: raw.into(), added_unix: None, folder: vec![raw.into()] };
    assert_eq!(s.import_bookmarks("Incoming", &[mark]), 1);
    assert!(s.is_bookmarked(clean));
    assert_eq!(s.bookmarks().len(), 2);
    assert!(s.bookmarks().iter().all(|b| b.url == clean && b.title == clean));
    assert!(s.bookmarks().iter().any(|b| b.folder == ["Incoming", clean]));
    let h = s.history("docs", 4, None);
    assert_eq!(h.len(), 1);
    assert_eq!(h[0].url, clean);
    assert_eq!(h[0].title, clean);
    assert!(s.suggest("needle", 5).is_empty());
    s.record_download(&DownloadEntry {
        id: 0, url: raw.into(), path: "docs".into(), mime: String::new(), total_bytes: 5,
        received_bytes: 5, state: DownloadState::Completed, started_unix: 2,
    });
    assert_eq!(s.downloads(1)[0].url, clean);
    for table in ["history", "terms", "hosts", "bookmarks", "downloads"] {
        let count: i64 = s.conn.query_row(
            &format!("SELECT count(*) FROM {table} WHERE instr(url,'needle') > 0"),
            [], |r| r.get(0),
        ).unwrap();
        assert_eq!(count, 0, "{table}");
    }
    assert!(s.remove_bookmarks_for(clean));
    assert!(!s.is_bookmarked(raw));
}

#[test]
fn legacy_login_urls_are_private_but_still_removable() {
    let mut s = Store::open_in_memory();
    let raw = "https://user:needle@example.test/docs";
    let clean = "https://example.test/docs";
    s.record_visit_inner(raw, raw, 1).unwrap();
    s.record_visit_inner("https://user:needle@example.test:443/docs", raw, 1).unwrap();
    s.add_bookmark_inner(raw, raw, &[]).unwrap();
    s.record_visit("https://example.test/other", "Unrelated", 2);
    let mut s = Store::with_index(s.conn);
    assert!(s.suggest("needle", 10).is_empty());
    assert!(s.suggest("user", 10).is_empty());
    assert!(s.history("needle", 10, None).is_empty());
    assert_eq!(s.history("docs", 10, None)[0].url, clean);
    assert_eq!(s.first_bookmarks(1)[0].title, clean);
    assert!(s.is_bookmarked(clean));
    assert!(s.remove_bookmarks_for(clean));
    assert!(!s.is_bookmarked(clean));
    s.forget_url(clean).unwrap();
    let gone: bool = s.conn.query_row("SELECT NOT EXISTS(SELECT 1 FROM hosts WHERE instr(url,'needle') > 0)", [], |r| r.get(0)).unwrap();
    assert!(gone);
    assert_eq!(s.history("", 10, None).len(), 1);
    assert_eq!(s.history("", 10, None)[0].title, "Unrelated");
}

#[test]
fn paging_history_resumes_inside_a_timestamp_and_obeys_the_filtered_order() {
    let mut store = Store::open_in_memory();
    for n in (0..41).rev() {
        store.record_visit(&format!("https://history.test/{n:02}"),
            if n % 2 == 0 { "Even title" } else { "Odd title" }, 12 - n / 17);
    }
    for query in ["", "ODD test", "even Title", "nothing"] {
        let all = store.history(query, 50, None);
        for size in [1, 2, 3, 8, 17, 20, 41, 50] {
            let mut visits = Vec::new();
            let mut cursor = None;
            loop {
                let (part, next) = store.history_page(query, size, cursor);
                assert!(part.len() <= size);
                visits.extend(part);
                assert_eq!(next.is_some(), visits.len() < all.len());
                if next.is_none() { break }
                cursor = next;
            }
            assert_eq!(visits, all, "{query:?}, {size}");
        }
    }
    assert_eq!(store.history("", 50, Some(11)).len(), 7);
    assert!(store.history_page("", 0, None).1.is_none());
}

#[test]
fn a_match_only_on_hidden_credentials_cannot_hide_or_advertise_another_history_page() {
    let mut s = Store::open_in_memory();
    for prefix in ["a", "c", "z"] {
        let raw = format!("https://{prefix}:secret@x.test/");
        s.record_visit_inner(&raw, &raw, 42).unwrap();
    }
    for prefix in ["b", "d"] {
        s.record_visit(&format!("https://{prefix}.test/"), "Public secret", 42);
    }
    let (first, cursor) = s.history_page("secret", 1, None);
    assert_eq!(first[0].url, "https://b.test/");
    assert!(cursor.is_some());
    let (second, end) = s.history_page("secret", 1, cursor);
    assert_eq!(second[0].url, "https://d.test/");
    assert!(end.is_none());
    assert_eq!(s.history("secret", 2, None).len(), 2);
}

#[test]
fn continuing_a_large_imported_timestamp_seeks_to_the_next_url() {
    use rusqlite::StatementStatus;
    let s = Store::open_in_memory();
    s.conn.execute_batch(
        "WITH RECURSIVE nums(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM nums WHERE i < 8192)
         INSERT INTO history(url, url_lower, title, visit_count, last_visit)
         SELECT printf('https://history.test/%05d',i), '', 'Sample', 1, 0 FROM nums;",
    ).unwrap();
    let (_, cursor) = s.history_page("sample", 8100, None);
    assert!(cursor.is_some());
    let (sql, args) = history_select(&HistoryRange::Page(cursor));
    let mut stmt = s.conn.prepare(&sql).unwrap();
    let first: String = stmt.query_row(params_from_iter(args.iter()), |row| row.get(0)).unwrap();
    assert_eq!(first, "https://history.test/08101");
    assert_eq!(stmt.get_status(StatementStatus::Sort), 0);
    // Plenty of headroom for VM changes. A scan of the prefix takes
    // thousands of steps before SQLite can return even one row.
    let steps = stmt.get_status(StatementStatus::VmStep);
    assert!(steps < 512, "revisited the earlier URLs in {steps} steps");
}

#[test]
fn a_continuation_uses_the_public_sort_order_for_a_legacy_login() {
    let mut s = Store::open_in_memory();
    s.record_visit("https://a.test/", "Alpha", 99);
    for user in ["b", "c"] {
        let raw = format!("https://{user}:hidden@z.test/{user}");
        s.record_visit_inner(&raw, &raw, 99).unwrap();
    }
    s.record_visit("https://d.test/", "Delta", 99);
    s.record_visit("https://older.test/", "Older", 98);
    for indexed in [true, false] {
        if !indexed { s.conn.execute_batch("DROP INDEX idx_history_order").unwrap(); }
        let mut cursor = None;
        for url in ["https://a.test/", "https://d.test/", "https://z.test/b", "https://z.test/c", "https://older.test/"] {
            let (part, next) = s.history_page("test", 1, cursor);
            assert_eq!(part.len(), 1);
            assert_eq!(part[0].url, url);
            assert!(!part[0].title.contains("hidden"));
            cursor = next;
        }
        assert!(cursor.is_none());
    }
}

#[test]
fn history_search_depends_only_on_the_visible_url_and_title() {
    for login in ["alice", "zoe"] {
        let mut s = Store::open_in_memory();
        let raw = format!("https://{login}:hidden@apple.test/");
        s.record_visit_inner(&raw, "Welcome", 5).unwrap();
        s.record_visit_inner("https://ref.test/", &format!("See {raw}"), 4).unwrap();
        s.record_visit("https://docs.test/path/@a", "name@example.test", 3);
        for query in ["https://a", "https://apple.test/", "HTTPS://APPLE.TEST"] {
            let (one, next) = s.history_page(query, 1, None);
            assert_eq!(one.len(), 1, "{query} {login}");
            assert_eq!(one[0].url, "https://apple.test/");
            assert!(next.is_some());
            let (two, end) = s.history_page(query, 1, next);
            assert_eq!(two.len(), 1);
            assert_eq!(two[0].title, "See https://apple.test/");
            assert!(end.is_none());
        }
        for query in ["alice", "zoe", "https://z", "hidden", "other"] {
            assert!(s.history(query, 5, None).is_empty());
        }
        let mail = s.history("example.test @a", 5, None);
        assert_eq!(mail.len(), 1);
        assert_eq!(mail[0].title, "name@example.test");
        assert_eq!(s.history("https://apple welcome", 5, None).len(), 1);
    }
}

#[test]
fn history_matches_non_ascii_titles_and_long_searches_as_literals() {
    let mut s = Store::open_in_memory();
    s.record_visit("https://example.test/guide", "CAFÉ — Δοκιμή", 31);
    s.record_visit("https://example.test/quotes", "After 10%_ / \"Today\"", 30);
    s.record_visit("https://example.test/read", "A guide to Rust", 29);
    for q in ["café", "δοκιμή GUIDe", "EXAMPLE CAFÉ"] {
        let found = s.history(q, 10, None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "CAFÉ — Δοκιμή");
    }
    assert_eq!(s.history("%_ \"today\"", 10, None).len(), 1);
    assert_eq!(s.history(&"guide ".repeat(1100), 10, None).len(), 2);
}

#[test]
fn hidden_usernames_cannot_determine_the_last_result_or_the_next_page() {
    for login in ["alice", "zoe"] {
        let mut s = Store::open_in_memory();
        let displayed = "https://apple.test/";
        s.record_visit_inner(&format!("https://{login}:hidden@apple.test/"), "Older login", 42).unwrap();
        s.record_visit(&format!("{displayed}z"), "Last", 42);
        s.record_visit(displayed, "Public", 42);
        s.record_visit("https://apple.test/a@b", "Path", 42);
        s.record_visit_inner("https://second:private@apple.test/", "Other login", 42).unwrap();
        s.record_visit("https://apple.test/older", "Yesterday", 41);
        let expected = ["Older login", "Public", "Other login", "Path", "Last", "Yesterday"];
        for size in [1, 2, 3, 4, 5, 6] {
            let mut cursor = None;
            let mut actual = Vec::new();
            for part in expected.chunks(size) {
                let (page, next) = s.history_page(displayed, size, cursor);
                assert_eq!(page.len(), part.len());
                actual.extend(page.into_iter().map(|item| item.title));
                cursor = next;
            }
            assert!(cursor.is_none());
            assert_eq!(actual, expected);
            assert_eq!(s.history(displayed, size, None).into_iter().map(|h| h.title).collect::<Vec<_>>(), expected[..size]);
        }
        assert_eq!(s.history(displayed, 10, Some(42)).len(), 1);
    }
}

#[test]
fn login_history_is_read_once_then_forgotten_with_the_underlying_visits() {
    use rusqlite::StatementStatus;
    let mut s = Store::open_in_memory();
    for n in 0..128 {
        s.record_visit(&format!("https://public.test/@name/{n}"), "Public", 100);
    }
    for (n, time) in [(1, 102), (2, 100), (3, 88)] {
        let raw = format!("https://user:private@alias.test/{n}");
        s.record_visit_inner(&raw, &raw, time).unwrap();
    }
    let (_, mut cursor) = s.history_page("", 30, None);
    {
        let stmt = s.conn.prepare_cached(HISTORY_LOGINS).unwrap();
        assert!(stmt.reset_status(StatementStatus::VmStep) > 0);
    }
    while cursor.is_some() {
        let (_, next) = s.history_page("", 30, cursor);
        cursor = next;
    }
    assert_eq!(s.conn.prepare_cached(HISTORY_LOGINS).unwrap().get_status(StatementStatus::VmStep), 0);
    assert_eq!(s.history("alias.test", 10, None).len(), 3);
    assert!(s.history("private", 3, None).is_empty());
    s.forget_url("https://alias.test/2").unwrap();
    let urls = |s: &Store| s.history("alias.test", 10, None).into_iter().map(|v| v.url).collect::<Vec<_>>();
    assert_eq!(urls(&s), ["https://alias.test/1", "https://alias.test/3"]);
    s.forget_since(101).unwrap();
    assert_eq!(urls(&s), ["https://alias.test/3"]);
    s.forget_all_history().unwrap();
    assert!(s.history("", 10, None).is_empty());
    s.record_visit("https://fresh.test/", "New", 103);
    assert_eq!(s.history("", 10, None).len(), 1);
}

#[test]
fn a_second_connection_cannot_revive_an_old_login_after_clearing_history() {
    let dir = temp_dir("clear-cached-legacy");
    {
        let mut first = Store::open(&dir).unwrap();
        first.record_visit_inner("https://a:secret@legacy.test/", "Legacy", 42).unwrap();
        let mut second = Store::open(&dir).unwrap();
        assert_eq!(first.history("", 5, None).len(), 1);
        second.forget_all_history().unwrap();
        assert!(first.history("", 5, None).is_empty());
        second.record_visit("https://new.test/", "Fresh", 42);
        assert_eq!(first.history("", 5, None)[0].title, "Fresh");
        assert!(first.history("Legacy", 1, None).is_empty());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_legacy_index_holds_only_public_keys_and_streams_larger_profiles() {
    let mut s = Store::open_in_memory();
    let long = "x".repeat(32768);
    for i in 0..70 {
        let raw = format!("https://l{i}:hidden@keys.test/{i:04}");
        s.conn.execute("INSERT INTO history(url, url_lower, title, visit_count, last_visit)
                        VALUES(?1,'',?2,1,200)", params![raw, long]).unwrap();
    }
    assert_eq!(s.history("", 1, None).len(), 1);
    {
        let cache = s.history_logins().unwrap();
        assert_eq!(cache.keys.len(), 70);
        assert!(cache.keys.iter().all(|k| k.url.len() < 50 && !k.url.contains('@')));
    }
    s.forget_all_history().unwrap();
    // The alias index has a byte budget independent of the number of rows.
    let path = "p".repeat(3600);
    for i in 0..630 {
        let raw = format!("https://l{:04}:hidden@overflow.test/{i:04}/{path}", 630 - i);
        s.conn.execute("INSERT INTO history(url, url_lower, title, visit_count, last_visit)
                        VALUES(?1,'',?2,1,200)", params![raw, format!("Sample {i:04}")]).unwrap();
    }
    s.record_visit("https://earlier.test/", "First", 201);
    s.record_visit("https://later.test/", "Older", 199);
    let (first, next) = s.history_page("", 4, None);
    assert_eq!(first.iter().map(|h| h.title.as_str()).collect::<Vec<_>>(), ["First", "Sample 0000", "Sample 0001", "Sample 0002"]);
    assert!(s.history_logins().unwrap().overflow);
    assert!(s.history_logins().unwrap().keys.is_empty());
    let (second, more) = s.history_page("", 4, next);
    assert_eq!(second[0].title, "Sample 0003");
    assert!(more.is_some());
    assert_eq!(s.history("sample 0619", 1, None)[0].title, "Sample 0619");
    assert!(s.history("hidden", 1, None).is_empty());
    assert_eq!(s.history("", 1, Some(200))[0].title, "Older");
    let index = s.history_selection("", None).unwrap();
    assert_eq!(index.count(), 632);
    let selection = s.conn.prepare_cached(HISTORY_SELECTION).unwrap();
    use rusqlite::StatementStatus::VmStep;
    assert!(selection.reset_status(VmStep) > 0);
    for start in (0..632).rev().step_by(45) {
        let batch = index.page(&s, start, 45).unwrap();
        assert_eq!(batch.len(), 45.min(632 - start));
        if start > 0 && start < 631 { assert_eq!(batch[0].title, format!("Sample {:04}", start - 1)); }
    }
    assert_eq!(selection.get_status(VmStep), 0, "repeated the public-order scan");
    drop(selection);
    s.forget_url(&format!("https://overflow.test/0600/{path}")).unwrap();
    assert!(s.history_logins.borrow().version.is_none());
    assert!(s.history_logins().unwrap().overflow);
    s.forget_since(200).unwrap();
    assert_eq!(s.history("", 2, None).len(), 1);
    assert!(!s.history_logins().unwrap().overflow);
    s.forget_all_history().unwrap();
    assert!(s.history("", 1, None).is_empty());
    assert!(!s.history_logins().unwrap().overflow);
}

#[test]
fn the_oldest_history_window_matches_browsing_forward_through_ties() {
    let mut s = Store::open_in_memory();
    for n in (0..27).rev() {
        let url = format!("https://examples.test/{n:02}");
        s.record_visit_inner(&url, "See https://user:hidden@examples.test/", n / 12).unwrap();
    }
    let all = s.history("", 100, None);
    assert_eq!(s.history_size(), Some(27));
    for count in [0, 1, 8, 12, 26, 27, 28] {
        let tail = s.newer_history(None, count).unwrap();
        assert_eq!(tail, all[all.len().saturating_sub(count)..]);
        assert!(tail.iter().all(|h| !h.title.contains("hidden")));
    }
    let mut old = Store::open_in_memory();
    old.record_visit_inner("https://old:hidden@examples.test/00", "Old", 0).unwrap();
    old.record_visit("https://examples.test/00", "Current", 1);
    assert_eq!(old.history_size(), None);
    assert!(old.newer_history(None, 1).is_none());
    old.forget_url("https://examples.test/00").unwrap();
    assert_eq!(old.history_size(), Some(0));
    assert!(old.newer_history(None, 1).unwrap().is_empty());
}

#[test]
fn reverse_navigation_seeks_within_one_large_timestamp_and_continues_to_newer_days() {
    use rusqlite::StatementStatus;
    let s = Store::open_in_memory();
    s.conn.execute_batch(
        "WITH RECURSIVE nums(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM nums WHERE i < 8192)
         INSERT INTO history(url, url_lower, title, visit_count, last_visit)
         SELECT printf('https://history.test/%05d',i), '', 'Sample', 1, i < 80 FROM nums;",
    ).unwrap();
    let url = "https://history.test/00095";
    let part = s.newer_history(Some((0, url)), 20).unwrap();
    assert_eq!(part.first().unwrap().url, "https://history.test/00075");
    assert_eq!(part.last().unwrap().url, "https://history.test/00094");
    let stmt = s.conn.prepare_cached(HISTORY_NEWER_TIE).unwrap();
    assert_eq!(stmt.get_status(StatementStatus::Sort), 0);
    let steps = stmt.get_status(StatementStatus::VmStep);
    assert!(steps < 512, "rescanned the older URL prefix in {steps} steps");
}

#[test]
fn ordered_history_fetches_only_the_selected_public_rows_and_expires_after_writes() {
    let mut s = Store::open_in_memory();
    s.record_visit_inner("https://first:private@alias.test/a", "Old match", 90).unwrap();
    s.record_visit_inner("https://other:password@alias.test/a", "New match", 100).unwrap();
    s.record_visit_inner("https://later:login@alias.test/a", "Also match", 100).unwrap();
    s.record_visit("https://alias.test/a", "Latest", 110);
    s.record_visit("https://alias.test/b@home", "Match", 100);
    s.record_visit("https://first.test/", "Match", 200);
    for query in ["", "MaTCH", "private", "later", "match old", "@home"] {
        let focus = "https://alias.test/a";
        let order = s.history_selection(query, Some(focus)).unwrap();
        let mut expected = s.history(query, 20, None);
        let mut seen = std::collections::HashSet::new();
        expected.retain(|entry| seen.insert(entry.url.clone()));
        assert_eq!(order.count(), expected.len());
        assert_eq!(order.focus, expected.iter().position(|h| h.url == focus));
        for offset in 0..=expected.len() {
            assert_eq!(order.page(&s, offset, 2).unwrap(), expected[offset..expected.len().min(offset + 2)]);
        }
        assert_eq!(s.conn.query_row("SELECT count(*) FROM sqlite_temp_master WHERE name='picked_visits'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }
    let order = s.history_selection("match", None).unwrap();
    s.forget_all_history().unwrap();
    s.record_visit("https://new.test/", "Something else", 200);
    assert!(order.page(&s, 0, 1).is_none());
    let fresh = s.history_selection("else", None).unwrap();
    assert_eq!(fresh.page(&s, 0, 1).unwrap()[0].url, "https://new.test/");
}

#[test]
fn a_history_selection_cannot_move_to_another_profile_or_survive_an_external_clear() {
    let mut one = Store::open_in_memory();
    let mut other = Store::open_in_memory();
    one.record_visit("https://first.test/", "First", 1);
    other.record_visit("https://other.test/", "Other", 1);
    let order = one.history_selection("First", None).unwrap();
    assert!(order.page(&other, 0, 1).is_none());
    let dir = temp_dir("selected-visits");
    {
        let mut first = Store::open(&dir).unwrap();
        first.record_visit("https://a.test/", "First", 1);
        let mut second = Store::open(&dir).unwrap();
        let selection = first.history_selection("first", None).unwrap();
        assert_eq!(selection.page(&first, 0, 1).unwrap().len(), 1);
        // A writer committing after validation cannot change the rows of
        // the in-progress seek. Discard its result as soon as the writer wins.
        let during = selection.snapshot().read(&first, || {
            second.forget_all_history().unwrap();
            let rows = first.newer_history(None, 1).unwrap();
            assert_eq!(rows[0].url, "https://a.test/");
            rows
        });
        assert!(during.is_none(), "must not publish a superseded read");
        assert!(!selection.snapshot().current(&first));
        second.record_visit("https://b.test/", "Other", 2);
        assert!(selection.page(&first, 0, 1).is_none());
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_old_download_selection_cannot_remove_a_replacement_with_the_same_id() {
    let mut s = Store::open_in_memory();
    s.conn.execute(
        "INSERT INTO downloads(id,url,path,state,started_unix)
         VALUES(7,'https://secret:pass@files.test/manual','old.txt','Completed',123)",
        [],
    ).unwrap();
    let mut shown = s.stored_downloads(1).unwrap().pop().unwrap();
    assert_eq!(shown.entry.url, "https://files.test/manual");
    assert_eq!(s.download(7).unwrap().as_ref(), Some(&shown));
    let old = shown.clone();
    shown.entry.path = "new.txt".into();
    assert_eq!(s.record_download(&shown.entry), 7);
    assert!(!s.forget_matching_download(&old).unwrap());
    assert_eq!(s.download(7).unwrap().as_ref(), Some(&shown));
    s.conn.execute("UPDATE downloads SET url='https://me@files.test/manual' WHERE id=7", []).unwrap();
    assert!(s.forget_matching_download(&shown).unwrap());
    assert!(!s.forget_matching_download(&shown).unwrap());
    assert!(s.download(7).unwrap().is_none());
}

#[test]
fn file_identity_requires_an_atomic_completion_and_cannot_survive_record_reuse() {
    let mut s = Store::open_in_memory();
    let mut row = DownloadEntry {
        id: 0, url: "https://files.test/paper".into(), path: "paper.txt".into(), mime: String::new(),
        total_bytes: 30, received_bytes: 30, state: DownloadState::Completed, started_unix: 3,
    };
    row.id = s.record_download_file(&row, b"fileA").unwrap();
    let shown = s.download(row.id).unwrap().unwrap();
    assert_eq!(s.stored_downloads(1).unwrap(), std::slice::from_ref(&shown));
    assert_eq!(shown.file_id.as_deref(), Some(b"fileA".as_slice()));
    let id = s.record_download_file(&row, b"fileB").unwrap();
    assert_eq!(id, row.id);
    assert!(!s.forget_matching_download(&shown).unwrap());
    assert_eq!(s.download(id).unwrap().unwrap().file_id, Some(b"fileB".to_vec()));
    s.conn.execute_batch(
        "CREATE TRIGGER fail_identity BEFORE INSERT ON download_files BEGIN SELECT RAISE(ABORT,'test'); END;"
    ).unwrap();
    row.path = "other.txt".into();
    assert!(s.record_download_file(&row, b"fileC").is_err());
    let previous = s.download(id).unwrap().unwrap();
    assert_eq!(previous.entry.path, "paper.txt");
    assert_eq!(previous.file_id, Some(b"fileB".to_vec()));
    // A writer predating the extra table updates only downloads.
    s.record_download(&row);
    assert!(s.download(id).unwrap().unwrap().file_id.is_none());
    row.state = DownloadState::Cancelled;
    assert!(s.record_download_file(&row, b"cancelled").is_err());
    s.conn.execute_batch("DROP TRIGGER fail_identity").unwrap();
    row.state = DownloadState::Completed;
    s.record_download_file(&row, b"fileD").unwrap();
    s.forget_download(id);
    assert_eq!(s.conn.query_row("SELECT count(*) FROM download_files", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn opening_a_store_rewrites_inline_download_payloads_and_keeps_file_identity() {
    let dir = temp_dir("inline");
    {
        let mut s = Store::open(&dir).unwrap();
        let row = DownloadEntry {
            id: 0, url: "https://files.test/a".into(), path: "a.txt".into(), mime: String::new(),
            total_bytes: 1, received_bytes: 1, state: DownloadState::Completed, started_unix: 1,
        };
        let id = s.record_download_file(&row, b"proof").unwrap();
        let payload = format!("DATA:text/plain,{}", "x".repeat(300_000));
        s.conn.execute("UPDATE downloads SET url = ?1 WHERE id = ?2", params![payload, id]).unwrap();
        s.conn.execute("INSERT INTO download_files VALUES (?1, x'70726f6f66')", [id]).unwrap();
    }
    let s = Store::open(&dir).unwrap();
    let url: String = s.conn.query_row("SELECT url FROM downloads", [], |r| r.get(0)).unwrap();
    assert_eq!(url, "Data page");
    assert_eq!(s.stored_downloads(1).unwrap()[0].file_id.as_deref(), Some(b"proof".as_slice()));
    drop(s);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn is_bookmarked_cache_invalidates_immediately_on_mutations() {
    let mut s = Store::open_in_memory();
    let url = "https://cache.test/page";
    assert!(!s.is_bookmarked(url));
    assert!(!s.is_bookmarked(url)); // hits cache
    let id = s.add_bookmark(url, "Cache Test", &[]);
    assert!(s.is_bookmarked(url));
    assert!(s.is_bookmarked(url)); // hits cache
    assert!(s.remove_bookmark(id));
    assert!(!s.is_bookmarked(url));
}

#[test]
fn zero_alloc_title_and_url_match_helpers_handle_ascii_and_unicode() {
    assert!(title_matches("Rust Programming Language", "prog"));
    assert!(title_matches("Exo-Browser", "brow"));
    assert!(!title_matches("Exo-Browser", "exo-brow"));
    assert!(title_matches("Über Café Guide", "caf"));
    assert!(url_prefix_match("https://WWW.Example.com/docs", "example.com/do"));
    assert_eq!(
        url_inline("https://www.Example.com/Docs", "example.com/d"),
        Some("ocs".to_string())
    );
}

#[test]
#[ignore = "workload benchmark"]
fn bench_store_suggest_and_open() {
    let dir = temp_dir("bench-suggest");
    {
        let s = Store::open(&dir).unwrap();
        let base_ts = now_unix() - 86_400 * 30;
        let domains = [
            "github.com", "docs.rs", "news.ycombinator.com", "reddit.com",
            "crates.io", "wikipedia.org", "stackoverflow.com", "youtube.com",
            "steampowered.com", "mozilla.org", "rust-lang.org", "cloudflare.com",
        ];
        let words = ["rust", "browser", "shader", "glass", "async", "windows", "sqlite", "gpu", "video", "guide"];
        s.conn.execute_batch("BEGIN").unwrap();
        for i in 0..3000usize {
            let dom = domains[i % domains.len()];
            let w1 = words[i % words.len()];
            let w2 = words[(i * 3 + 1) % words.len()];
            let url = format!("https://{dom}/{w1}/{w2}/page-{i}");
            let title = format!("{w1} {w2} documentation reference #{i}");
            let ts = base_ts + (i as i64) * 600;
            let _ = s.conn.execute(
                "INSERT OR REPLACE INTO history(url, url_lower, host, title, visit_count, last_visit, typed)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![url, url.to_lowercase(), dom, title, (i % 15) as i64 + 1, ts, i64::from(i % 7 == 0)],
            );
            let _ = s.conn.execute("INSERT OR IGNORE INTO terms(word, url) VALUES (?1, ?2)", params![w1, url]);
            let _ = s.conn.execute("INSERT OR IGNORE INTO terms(word, url) VALUES (?1, ?2)", params![w2, url]);
            if i < 400 {
                let _ = s.conn.execute(
                    "INSERT INTO bookmarks(url, title, folder, folder_key, added_unix, position)
                     VALUES (?1, ?2, '[]', '', ?3, ?4)",
                    params![url, title, ts, i as i64],
                );
            }
        }
        rebuild_hosts(&s.conn).unwrap();
        s.conn.execute_batch("COMMIT").unwrap();
    }

    let t_open = std::time::Instant::now();
    let store = Store::open(&dir).unwrap();
    let open_ms = t_open.elapsed().as_secs_f64() * 1000.0;

    let queries = [
        "g", "gi", "git", "github", "github.com/rust", "rust", "glass", "shader",
        "docs", "win", "sql", "video", "rust gpu", "https://docs.rs/a", "stea", "y",
    ];
    let t_sug = std::time::Instant::now();
    let mut total_hits = 0usize;
    let iters = 200usize;
    for i in 0..iters {
        let q = queries[i % queries.len()];
        total_hits += std::hint::black_box(store.suggest(q, 8)).len();
    }
    let sug_ms = t_sug.elapsed().as_secs_f64() * 1000.0;
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);

    eprintln!(
        "[exo-store-bench] open={open_ms:.2}ms | suggest({iters})={sug_ms:.2}ms ({:.1}us/query, hits={total_hits})",
        (sug_ms * 1000.0) / iters as f64,
    );
}

proptest::proptest! {
    #[test]
    fn prop_store_state_machine_matches_reference_model(
        ops in proptest::collection::vec((0u8..7, 0usize..8, 1i64..500), 1..40)
    ) {
        let mut store = Store::open_in_memory();
        let urls = [
            "https://alpha.test/one",
            "https://alpha.test/two",
            "https://beta.test/docs",
            "https://www.gamma.test/news",
            "https://delta.test/video",
            "https://user:secretpass@alpha.test/one",
            "https://epsilon.test/guide",
            "https://zeta.test/app",
        ];
        let titles = [
            "Alpha Guide", "Alpha Two", "Beta Docs", "Gamma News",
            "Delta Video", "Login https://u:secretpass@alpha.test/", "Epsilon", "Zeta App",
        ];
        let mut ref_history: std::collections::BTreeMap<String, i64> = std::collections::BTreeMap::new();
        let mut ref_bookmarks: std::collections::BTreeMap<i64, String> = std::collections::BTreeMap::new();
        let mut clock = 1_700_000_000i64;

        for (op, idx, dt) in ops {
            clock += dt;
            let raw_url = urls[idx];
            let clean_url = exo_url::without_userinfo(raw_url).into_owned();
            let title = titles[idx];
            match op {
                0 | 1 => {
                    store.record_visit(raw_url, title, clock);
                    ref_history
                        .entry(clean_url)
                        .and_modify(|ts| *ts = (*ts).max(clock))
                        .or_insert(clock);
                }
                2 => {
                    let id = store.add_bookmark(raw_url, title, &[]);
                    if id > 0 {
                        ref_bookmarks.insert(id, clean_url);
                    }
                }
                3 => {
                    if let Some((&id, _)) = ref_bookmarks.iter().next() {
                        proptest::prop_assert!(store.remove_bookmark(id));
                        ref_bookmarks.remove(&id);
                    }
                }
                4 => {
                    store.forget_url(raw_url).unwrap();
                    ref_history.remove(&clean_url);
                }
                5 => {
                    let cutoff = clock - 200;
                    store.forget_since(cutoff).unwrap();
                    ref_history.retain(|_, ts| *ts < cutoff);
                }
                _ => {
                    store.forget_all_history().unwrap();
                    ref_history.clear();
                }
            }

            // Invariant 1: is_bookmarked agrees with reference model for every URL.
            for u in &urls {
                let cu = exo_url::without_userinfo(u);
                let expected = ref_bookmarks.values().any(|b| b == cu.as_ref());
                proptest::prop_assert_eq!(store.is_bookmarked(u), expected);
            }

            // Invariant 2: no orphan hosts remain in `hosts` without backing `history` rows.
            let orphans: i64 = store.conn.query_row(
                "SELECT COUNT(*) FROM hosts h WHERE NOT EXISTS(SELECT 1 FROM history hi WHERE hi.host = h.host)",
                [],
                |r| r.get(0),
            ).unwrap();
            proptest::prop_assert_eq!(orphans, 0);

            // Invariant 3: no credentials ever leak into suggestions or history reads.
            for s in store.suggest("alpha", 10) {
                proptest::prop_assert!(!s.url.contains("secretpass"));
                proptest::prop_assert!(!s.title.contains("secretpass"));
            }
            for h in store.history("", 20, None) {
                proptest::prop_assert!(!h.url.contains("secretpass"));
                proptest::prop_assert!(!h.title.contains("secretpass"));
            }
        }
    }
}
