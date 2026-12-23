//! #176: the store-wide `store_meta` key/value rows other features keep
//! (the embedder canary fingerprint), read and written outside any session.

use super::codec::db_err;
use super::SqliteStore;
use crate::types::StoreError;

impl SqliteStore {
    pub(super) async fn read_meta(&self, key: &str) -> Result<Option<String>, StoreError> {
        sqlx::query_scalar("SELECT value FROM store_meta WHERE key = ?")
            .bind(key)
            .fetch_optional(self.pool())
            .await
            .map_err(|e| db_err("read store_meta", e))
    }

    pub(super) async fn write_meta(&self, key: &str, value: &str) -> Result<(), StoreError> {
        sqlx::query(
            "INSERT INTO store_meta (key, value) VALUES (?, ?) \
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        )
        .bind(key)
        .bind(value)
        .execute(self.pool())
        .await
        .map_err(|e| db_err("write store_meta", e))?;
        Ok(())
    }

    pub(super) async fn write_meta_if_absent(
        &self,
        key: &str,
        value: &str,
    ) -> Result<bool, StoreError> {
        let result = sqlx::query(
            "INSERT INTO store_meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO NOTHING",
        )
        .bind(key)
        .bind(value)
        .execute(self.pool())
        .await
        .map_err(|e| db_err("write store_meta if absent", e))?;
        Ok(result.rows_affected() > 0)
    }

    /// #304: replace the row only if it still holds `expected`, compared as
    /// the exact stored string (`store_meta.value` is `TEXT` under the
    /// default `BINARY` collation); `None` is "no row".
    pub(super) async fn write_meta_if_unchanged(
        &self,
        key: &str,
        expected: Option<&str>,
        value: &str,
    ) -> Result<bool, StoreError> {
        let Some(expected) = expected else {
            return self.write_meta_if_absent(key, value).await;
        };
        let result = sqlx::query("UPDATE store_meta SET value = ? WHERE key = ? AND value = ?")
            .bind(value)
            .bind(key)
            .bind(expected)
            .execute(self.pool())
            .await
            .map_err(|e| db_err("write store_meta if unchanged", e))?;
        Ok(result.rows_affected() == 1)
    }
}
