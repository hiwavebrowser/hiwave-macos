//! IndexedDB keeps its files only while this instance holds the profile's site-data lock (the
//! `localStorage` file's); otherwise its databases live in memory. Clearing site data deletes
//! them, and reports success only once the files are gone.

use rustkit_idb::service::{self, Realm};
use std::path::Path;

fn call(realm: &Realm, op: &str, args: serde_json::Value) -> serde_json::Value {
    serde_json::from_str(&realm.call("https://a.test|https://a.test", op, &args.to_string())).unwrap()
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn indexed_db_follows_the_profile_lock_and_clearing_deletes_its_files() {
    let base = std::env::temp_dir().join(format!("hiwave-idb-profile-test-{}", std::process::id()));
    let dir = base.join("profile");
    rustkit_engine::set_site_storage_dir(Some(&dir)).unwrap();
    assert_eq!(service::disk_dir(), Some(dir.join("indexeddb")));

    let realm = Realm::new();
    let opened = call(&realm, "open", serde_json::json!({ "name": "db", "version": 1 }));
    call(&realm, "commit", serde_json::json!({ "txn": opened["txn"] }));
    assert!(files(&dir.join("indexeddb")).contains(&"1.sqlite".to_string()));

    // Clearing site data closes the connection and deletes the database's file.
    rustkit_engine::clear_site_data().unwrap();
    let left: Vec<String> = files(&dir.join("indexeddb")).into_iter().filter(|n| !n.starts_with("catalog.sqlite")).collect();
    assert!(left.is_empty(), "left: {left:?}");
    drop(realm);

    // Another instance holds the profile: localStorage refuses it, and IndexedDB stays in memory.
    let other = base.join("other");
    let _held = rustkit_storage::LocalStore::open(&other).unwrap();
    assert!(rustkit_engine::set_site_storage_dir(Some(&other)).is_err());
    assert_eq!(service::disk_dir(), None);
    let realm = Realm::new();
    let opened = call(&realm, "open", serde_json::json!({ "name": "db", "version": 1 }));
    assert!(opened["txn"].is_u64());
    assert!(!other.join("indexeddb").exists());
    drop(realm);

    // Keeping site data turned off: the files go.
    rustkit_engine::set_site_storage_dir(None).unwrap();
    rustkit_engine::delete_site_storage(&dir).unwrap();
    assert!(!dir.join("indexeddb").join("catalog.sqlite").exists());
    drop(_held);
    let _ = std::fs::remove_dir_all(&base);
}
