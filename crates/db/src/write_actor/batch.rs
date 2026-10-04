//! WriteActor handlers — batch.

use super::*;

impl WriteActor {
    pub(super) async fn execute_insert_batch(
        &mut self,
        items: &[NewMediaItem],
    ) -> Result<u64, WriteError> {
        if items.is_empty() {
            return Ok(0);
        }

        use sqlx::QueryBuilder;
        const CHUNK_SIZE: usize = 500;

        let mut total_inserted: u64 = 0;
        for chunk in items.chunks(CHUNK_SIZE) {
            let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT OR IGNORE INTO media_items \
                     (id, library_id, path, size, mtime, created_at, updated_at, \
                      season_id, episode_number, album_id, track_number) ",
            );

            qb.push_values(chunk, |mut b, item| {
                b.push_bind(ItemId::new())
                    .push_bind(item.library_id())
                    .push_bind(item.path())
                    .push_bind(item.size())
                    .push_bind(item.mtime())
                    .push_bind(item.created_at())
                    .push_bind(item.updated_at())
                    .push_bind(item.season_id())
                    .push_bind(item.episode_number())
                    .push_bind(item.album_id())
                    .push_bind(item.track_number());
            });

            let r = qb.build().execute(&mut self.conn).await?;
            total_inserted += r.rows_affected();
        }

        Ok(total_inserted)
    }
    pub(super) async fn execute_update_size_mtime_batch(
        &mut self,
        updates: &[(ItemId, i64, i64)],
    ) -> Result<(), WriteError> {
        if updates.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        const CHUNK_SIZE: usize = 500;
        for chunk in updates.chunks(CHUNK_SIZE) {
            let mut qb =
                sqlx::QueryBuilder::<sqlx::Sqlite>::new("UPDATE media_items SET size = CASE id ");
            for (id, size, _) in chunk {
                qb.push(" WHEN ");
                qb.push_bind(id.clone());
                qb.push(" THEN ");
                qb.push_bind(*size);
            }
            qb.push(" END, mtime = CASE id ");
            for (id, _, mtime) in chunk {
                qb.push(" WHEN ");
                qb.push_bind(id.clone());
                qb.push(" THEN ");
                qb.push_bind(*mtime);
            }
            qb.push(" END, updated_at = ");
            qb.push_bind(now);
            qb.push(" WHERE id IN (");
            let mut sep = qb.separated(", ");
            for (id, _, _) in chunk {
                sep.push_bind(id.clone());
            }
            sep.push_unseparated(")");
            qb.build().execute(&mut self.conn).await?;
        }
        Ok(())
    }
    pub(super) async fn execute_clear_missing_batch(
        &mut self,
        item_ids: &[ItemId],
    ) -> Result<(), WriteError> {
        if item_ids.is_empty() {
            return Ok(());
        }

        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;
        const CHUNK_SIZE: usize = 500;
        for chunk in item_ids.chunks(CHUNK_SIZE) {
            let mut qb = sqlx::QueryBuilder::<sqlx::Sqlite>::new(
                "UPDATE media_items SET missing_since = NULL, updated_at = ",
            );
            qb.push_bind(now);
            qb.push(" WHERE id IN (");
            let mut sep = qb.separated(", ");
            for id in chunk {
                sep.push_bind(id.clone());
            }
            sep.push_unseparated(")");
            qb.build().execute(&mut self.conn).await?;
        }
        Ok(())
    }
    pub(super) async fn execute_mark_missing_batch(
        &mut self,
        item_ids: &[ItemId],
        missing_since: i64,
    ) -> Result<(), WriteError> {
        if item_ids.is_empty() {
            return Ok(());
        }

        const CHUNK_SIZE: usize = 500;
        for chunk in item_ids.chunks(CHUNK_SIZE) {
            let mut qb =
                sqlx::QueryBuilder::<sqlx::Sqlite>::new("UPDATE media_items SET missing_since = ");
            qb.push_bind(missing_since);
            qb.push(", updated_at = ");
            qb.push_bind(missing_since);
            qb.push(" WHERE id IN (");
            let mut sep = qb.separated(", ");
            for id in chunk {
                sep.push_bind(id.clone());
            }
            sep.push_unseparated(")");
            qb.build().execute(&mut self.conn).await?;
        }
        Ok(())
    }
}
