use super::*;

impl WriteActor {
    pub(super) async fn execute_insert_batch(
        &mut self,
        items: &[NewMediaItem],
    ) -> Result<Vec<InsertedMediaItem>, WriteError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }

        use sqlx::QueryBuilder;
        const CHUNK_SIZE: usize = 500;

        let mut inserted = Vec::with_capacity(items.len());
        for chunk in items.chunks(CHUNK_SIZE) {
            let mut qb = QueryBuilder::<sqlx::Sqlite>::new(
                "INSERT OR IGNORE INTO media_items \
                     (id, library_id, path, size, mtime, device_id, inode, created_at, updated_at, \
                      season_id, episode_number, album_id, track_number) ",
            );

            qb.push_values(chunk, |mut b, item| {
                b.push_bind(ItemId::new())
                    .push_bind(item.library_id())
                    .push_bind(item.path())
                    .push_bind(item.size())
                    .push_bind(item.mtime())
                    .push_bind(item.device_id())
                    .push_bind(item.inode())
                    .push_bind(item.created_at())
                    .push_bind(item.updated_at())
                    .push_bind(item.season_id())
                    .push_bind(item.episode_number())
                    .push_bind(item.album_id())
                    .push_bind(item.track_number());
            });
            qb.push(" RETURNING id, path");

            let rows = qb
                .build_query_as::<InsertedMediaItem>()
                .fetch_all(&mut self.conn)
                .await?;
            inserted.extend(rows);
        }

        Ok(inserted)
    }
    pub(super) async fn execute_update_size_mtime_batch(
        &mut self,
        updates: &[ScanItemUpdate],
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
            for u in chunk {
                qb.push(" WHEN ");
                qb.push_bind(u.id.clone());
                qb.push(" THEN ");
                qb.push_bind(u.size);
            }
            qb.push(" END, mtime = CASE id ");
            for u in chunk {
                qb.push(" WHEN ");
                qb.push_bind(u.id.clone());
                qb.push(" THEN ");
                qb.push_bind(u.mtime);
            }
            qb.push(" END, device_id = CASE id ");
            for u in chunk {
                qb.push(" WHEN ");
                qb.push_bind(u.id.clone());
                qb.push(" THEN ");
                qb.push_bind(u.device_id);
            }
            qb.push(" END, inode = CASE id ");
            for u in chunk {
                qb.push(" WHEN ");
                qb.push_bind(u.id.clone());
                qb.push(" THEN ");
                qb.push_bind(u.inode);
            }
            qb.push(" END, season_id = CASE id ");
            for u in chunk {
                qb.push(" WHEN ");
                qb.push_bind(u.id.clone());
                qb.push(" THEN ");
                qb.push_bind(u.season_id.as_ref());
            }
            qb.push(" END, episode_number = CASE id ");
            for u in chunk {
                qb.push(" WHEN ");
                qb.push_bind(u.id.clone());
                qb.push(" THEN ");
                qb.push_bind(u.episode_number);
            }
            qb.push(" END, updated_at = ");
            qb.push_bind(now);
            qb.push(" WHERE id IN (");
            let mut sep = qb.separated(", ");
            for u in chunk {
                sep.push_bind(u.id.clone());
            }
            sep.push_unseparated(")");
            qb.build().execute(&mut self.conn).await?;
        }
        Ok(())
    }

    pub(super) async fn execute_relink_batch(
        &mut self,
        updates: &[RelinkMediaItem],
    ) -> Result<u64, WriteError> {
        let mut changed = 0u64;
        for update in updates {
            let r = sqlx::query(
                "UPDATE media_items \
                    SET library_id = ?1, path = ?2, size = ?3, mtime = ?4, \
                        device_id = ?5, inode = ?6, season_id = ?7, episode_number = ?8, \
                        missing_since = NULL, updated_at = ?9 \
                  WHERE id = ?10 AND missing_since IS NOT NULL",
            )
            .bind(&update.library_id)
            .bind(&update.path)
            .bind(update.size)
            .bind(update.mtime)
            .bind(update.device_id)
            .bind(update.inode)
            .bind(update.season_id.as_ref())
            .bind(update.episode_number)
            .bind(update.updated_at)
            .bind(&update.id)
            .execute(&mut self.conn)
            .await?;
            changed += r.rows_affected();
        }
        Ok(changed)
    }

    pub(super) async fn execute_replace_scan_collisions(
        &mut self,
        library_id: &LibraryId,
        collisions: &[NewScanCollision],
    ) -> Result<u64, WriteError> {
        sqlx::query("DELETE FROM scan_collisions WHERE library_id = ?1")
            .bind(library_id)
            .execute(&mut self.conn)
            .await?;
        let mut inserted = 0u64;
        for c in collisions {
            let r = sqlx::query(
                "INSERT INTO scan_collisions \
                     (library_id, winner_item_id, loser_path, season_id, episode_number, \
                      created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )
            .bind(&c.library_id)
            .bind(&c.winner_item_id)
            .bind(&c.loser_path)
            .bind(&c.season_id)
            .bind(c.episode_number)
            .bind(c.created_at)
            .bind(c.updated_at)
            .execute(&mut self.conn)
            .await?;
            inserted += r.rows_affected();
        }
        Ok(inserted)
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
