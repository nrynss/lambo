//! #304: one check, run by every adapter, of
//! [`GraphStore::write_store_meta_if_unchanged`]: it writes over the exact
//! string the caller read and over no row when the caller read none, and
//! otherwise writes nothing and leaves the row as it was.
//!
//! The in-memory, SQLite and tiered stores run it in CI. The Postgres test
//! that calls it needs a live database, so the Postgres and Cockroach
//! statement is compiled here and never run.

// Each adapter's test calls this; a build with none of them compiles it unused.
#![cfg_attr(
    not(any(
        feature = "store-sqlite",
        feature = "store-memory",
        feature = "store-postgres"
    )),
    allow(dead_code)
)]

use crate::store::GraphStore;

/// Run the swap contract on `key`, which must have no row in `store`.
pub(crate) async fn swap_contract<S: GraphStore + ?Sized>(store: &S, key: &str) {
    let read = || async { store.read_store_meta(key).await.unwrap() };
    assert_eq!(read().await, None, "the key starts with no row");

    // `Some` over no row: refused, and no row appears.
    assert!(!store
        .write_store_meta_if_unchanged(key, Some("one"), "two")
        .await
        .unwrap());
    assert_eq!(read().await, None);

    // `None` over no row: written.
    assert!(store
        .write_store_meta_if_unchanged(key, None, "one")
        .await
        .unwrap());
    assert_eq!(read().await.as_deref(), Some("one"));

    // `None` over a row: refused.
    assert!(!store
        .write_store_meta_if_unchanged(key, None, "two")
        .await
        .unwrap());
    assert_eq!(read().await.as_deref(), Some("one"));

    // A different string: refused. The compare is exact: case, a trailing
    // space and a prefix are all other strings.
    for other in ["two", "ONE", "one ", "on", ""] {
        assert!(
            !store
                .write_store_meta_if_unchanged(key, Some(other), "two")
                .await
                .unwrap(),
            "{other:?} is not the stored string"
        );
        assert_eq!(read().await.as_deref(), Some("one"));
    }

    // The matching string: written, and the next swap is against the new row.
    assert!(store
        .write_store_meta_if_unchanged(key, Some("one"), "two")
        .await
        .unwrap());
    assert_eq!(read().await.as_deref(), Some("two"));
    assert!(!store
        .write_store_meta_if_unchanged(key, Some("one"), "three")
        .await
        .unwrap());
    assert_eq!(read().await.as_deref(), Some("two"));

    // Writing the string already there counts as a write.
    assert!(store
        .write_store_meta_if_unchanged(key, Some("two"), "two")
        .await
        .unwrap());
    assert_eq!(read().await.as_deref(), Some("two"));
}
