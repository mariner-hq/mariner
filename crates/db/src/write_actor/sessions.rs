use super::*;

impl WriteActor {
    /// The actor's command savepoint makes the live-session check, device and
    /// session inseparable with respect to logout and revocation.
    pub(super) async fn execute_redeem_device(
        &mut self,
        grant: &crate::models::session::DeviceGrant,
    ) -> Result<u64, WriteError> {
        if std::time::Instant::now() >= grant.deadline {
            return Ok(0);
        }
        let device = DeviceId::new();
        let inserted = sqlx::query!(
            "INSERT INTO devices (id, user_id, token, kind, label, first_seen_at, last_seen_at, created_at, updated_at)
             SELECT ?1, user_id, ?2, 'tv', 'Mariner TV', unixepoch(), unixepoch(), unixepoch(), unixepoch()
             FROM sessions WHERE id = ?3 AND user_id = ?4 AND expires_at > unixepoch()",
            device, grant.device_hash.as_str(), grant.approver, grant.user_id
        ).execute(&mut self.conn).await?;
        if inserted.rows_affected() == 0 {
            return Ok(0);
        }
        let session = crate::SessionId::new();
        sqlx::query!(
            "INSERT INTO sessions (id, token, user_id, device_id, last_seen_at, created_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, unixepoch(), unixepoch(), unixepoch() + ?5)",
            session, grant.session_hash.as_str(), grant.user_id, device, grant.lifetime_seconds
        ).execute(&mut self.conn).await?;
        Ok(1)
    }

    /// Set `pin_override_expires_at` to the session's own `expires_at`, scoping
    /// the override to the remaining session lifetime; 0 rows means the session
    /// is missing or already expired.
    pub(super) async fn execute_activate_pin_override(
        &mut self,
        token: &str,
    ) -> Result<u64, WriteError> {
        let r = sqlx::query(
            "UPDATE sessions \
                SET pin_override_expires_at = expires_at \
              WHERE token = ?1 AND expires_at > unixepoch()",
        )
        .bind(token)
        .execute(&mut self.conn)
        .await?;
        Ok(r.rows_affected())
    }
    pub(super) async fn execute_delete_expired_sessions(&mut self) -> Result<u64, WriteError> {
        let r = sqlx::query("DELETE FROM sessions WHERE expires_at <= unixepoch()")
            .execute(&mut self.conn)
            .await?;
        Ok(r.rows_affected())
    }
    /// Admin mass sign-out from the settings page; the caller's own token
    /// survives.
    pub(super) async fn execute_delete_all_sessions_except(
        &mut self,
        keep_token: &str,
    ) -> Result<u64, WriteError> {
        let r = sqlx::query("DELETE FROM sessions WHERE token != ?1")
            .bind(keep_token)
            .execute(&mut self.conn)
            .await?;
        Ok(r.rows_affected())
    }
    /// Self-service password change; scoped by `user_id`, so it never touches
    /// another account's sessions.
    pub(super) async fn execute_delete_user_sessions_except(
        &mut self,
        user_id: &UserId,
        keep_token: &str,
    ) -> Result<u64, WriteError> {
        let r = sqlx::query("DELETE FROM sessions WHERE user_id = ?1 AND token != ?2")
            .bind(user_id)
            .bind(keep_token)
            .execute(&mut self.conn)
            .await?;
        Ok(r.rows_affected())
    }
    /// Delete the library and every row referencing it or its media items, in FK
    /// order.
    pub(super) async fn execute_delete_library(
        &mut self,
        library_id: &LibraryId,
    ) -> Result<(), WriteError> {
        let statements = [
            // provider_ids has no SQL FK, so clear its rows for every
            // item/show/season in the library here.
            "DELETE FROM provider_ids WHERE entity_id IN \
                 (SELECT id FROM media_items WHERE library_id = ?1) \
                 OR entity_id IN (SELECT id FROM tv_shows WHERE library_id = ?1) \
                 OR entity_id IN (SELECT id FROM tv_seasons \
                    WHERE show_id IN (SELECT id FROM tv_shows WHERE library_id = ?1))",
            // metadata_refresh_state is polymorphic (no SQL FK).
            "DELETE FROM metadata_refresh_state WHERE \
                 (entity_type = 'movie' AND entity_id IN \
                    (SELECT id FROM media_items WHERE library_id = ?1)) \
                 OR (entity_type = 'show' AND entity_id IN \
                    (SELECT id FROM tv_shows WHERE library_id = ?1))",
            // provider_scores is likewise polymorphic (no SQL FK).
            "DELETE FROM provider_scores WHERE entity_id IN \
                 (SELECT id FROM media_items WHERE library_id = ?1) \
                 OR entity_id IN (SELECT id FROM tv_shows WHERE library_id = ?1) \
                 OR entity_id IN (SELECT id FROM tv_seasons \
                    WHERE show_id IN (SELECT id FROM tv_shows WHERE library_id = ?1))",
            // localized display fields / alternate titles are polymorphic too.
            "DELETE FROM metadata_translations WHERE \
                 entity_id IN (SELECT id FROM media_items WHERE library_id = ?1) \
                 OR entity_id IN (SELECT id FROM tv_shows WHERE library_id = ?1) \
                 OR entity_id IN (SELECT id FROM tv_seasons \
                    WHERE show_id IN (SELECT id FROM tv_shows WHERE library_id = ?1))",
            "DELETE FROM alternate_titles WHERE \
                 entity_id IN (SELECT id FROM media_items WHERE library_id = ?1) \
                 OR entity_id IN (SELECT id FROM tv_shows WHERE library_id = ?1)",
            "DELETE FROM share_tokens WHERE library_id = ?1 \
                 OR item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM metadata_overrides \
                 WHERE media_item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM media_item_trailers \
                 WHERE media_item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM media_item_images \
                 WHERE media_item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM media_metadata \
                 WHERE media_item_id IN (SELECT id FROM media_items WHERE library_id = ?1)",
            "DELETE FROM media_items WHERE library_id = ?1",
            "DELETE FROM tv_season_trailers \
                 WHERE season_id IN (SELECT ts.id FROM tv_seasons ts \
                    JOIN tv_shows s ON s.id = ts.show_id WHERE s.library_id = ?1)",
            "DELETE FROM tv_season_images \
                 WHERE season_id IN (SELECT ts.id FROM tv_seasons ts \
                    JOIN tv_shows s ON s.id = ts.show_id WHERE s.library_id = ?1)",
            "DELETE FROM tv_seasons \
                 WHERE show_id IN (SELECT id FROM tv_shows WHERE library_id = ?1)",
            "DELETE FROM tv_show_trailers \
                 WHERE show_id IN (SELECT id FROM tv_shows WHERE library_id = ?1)",
            "DELETE FROM tv_show_images \
                 WHERE show_id IN (SELECT id FROM tv_shows WHERE library_id = ?1)",
            "DELETE FROM tv_shows WHERE library_id = ?1",
            // scheduled_tasks.subject has no FK, so the library's scan task is
            // removed here — otherwise it would outlive the library and fail every
            // tick.
            "DELETE FROM scheduled_tasks WHERE kind = 'scan' AND subject = ?1",
            "DELETE FROM libraries WHERE id = ?1",
        ];

        for statement in statements {
            sqlx::query(statement)
                .bind(library_id.clone())
                .execute(&mut self.conn)
                .await?;
        }
        Ok(())
    }
    pub(super) async fn execute_prune_task_runs(
        &mut self,
        task_id: &str,
        keep: i64,
    ) -> Result<u64, WriteError> {
        let result = sqlx::query(
            "DELETE FROM task_runs WHERE task_id = ?1 AND id NOT IN \
                 (SELECT id FROM task_runs WHERE task_id = ?1 \
                  ORDER BY started_at DESC LIMIT ?2)",
        )
        .bind(task_id)
        .bind(keep)
        .execute(&mut self.conn)
        .await?;
        Ok(result.rows_affected())
    }

    /// Delete a single item and every row referencing it, in FK order.
    ///
    /// Most item-scoped FKs are `ON DELETE RESTRICT`, so those rows must go first
    /// in dependency order: `share_tokens`, `metadata_overrides`,
    /// `media_metadata`, then the item itself, whose CASCADE children (favorites,
    /// playback_state, collection_items, genres, cast/crew, technical info,
    /// subtitles, trickplay, downloads) clear themselves. Media files on disk are
    /// never touched — the caller removes server-owned caches.
    pub(super) async fn execute_delete_item(&mut self, item_id: &ItemId) -> Result<(), WriteError> {
        let statements = [
            // provider_ids is polymorphic (no FK): an item is a movie or an
            // episode, so clear both entity types.
            "DELETE FROM provider_ids WHERE entity_type IN ('movie','episode') AND entity_id = ?1",
            "DELETE FROM metadata_refresh_state WHERE entity_type = 'movie' AND entity_id = ?1",
            "DELETE FROM provider_scores WHERE entity_type IN ('movie','episode') AND entity_id = ?1",
            "DELETE FROM metadata_translations WHERE entity_type IN ('movie','episode') AND entity_id = ?1",
            "DELETE FROM alternate_titles WHERE entity_type = 'movie' AND entity_id = ?1",
            "DELETE FROM share_tokens WHERE item_id = ?1",
            "DELETE FROM metadata_overrides WHERE media_item_id = ?1",
            "DELETE FROM media_item_trailers WHERE media_item_id = ?1",
            "DELETE FROM media_item_images WHERE media_item_id = ?1",
            "DELETE FROM media_metadata WHERE media_item_id = ?1",
            "DELETE FROM media_items WHERE id = ?1",
        ];

        for statement in statements {
            sqlx::query(statement)
                .bind(item_id.clone())
                .execute(&mut self.conn)
                .await?;
        }
        Ok(())
    }

    /// Members and their resolution share one savepoint, so neither can be
    /// recorded without the other.
    pub(super) async fn execute_resolve_duplicates(
        &mut self,
        request: &ResolveDuplicatesWrite,
    ) -> Result<(), WriteError> {
        for item_id in &request.item_ids {
            self.execute_delete_item(item_id).await?;
        }
        sqlx::query(
            "INSERT INTO duplicate_resolutions (id, group_key, action, resolved_by, resolved_at) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(group_key) DO UPDATE SET \
                 action = excluded.action, \
                 resolved_by = excluded.resolved_by, \
                 resolved_at = excluded.resolved_at",
        )
        .bind(request.id.as_str())
        .bind(&request.group_key)
        .bind(request.action.as_str())
        .bind(request.resolved_by.as_deref())
        .bind(request.resolved_at)
        .execute(&mut self.conn)
        .await?;
        Ok(())
    }
    /// Find-or-insert across two tables that must be atomic, returning the
    /// `(normalized_title, season_number) → SeasonId` map so the scanner can
    /// stamp `season_id` onto new media items.
    pub(super) async fn execute_scaffold_tv_hierarchy(
        &mut self,
        library_id: &LibraryId,
        entries: &[(String, i64, String)],
    ) -> Result<ScaffoldMap, WriteError> {
        let mut map: ScaffoldMap = std::collections::HashMap::new();
        let mut created_shows: std::collections::HashMap<String, ShowId> =
            std::collections::HashMap::new();
        let now = crate::util::now_secs()
            .map_err(|e| WriteError::Repository(ModelError::DatabaseError(e.to_string())))?;

        for (normalized_title, season_num, original_title) in entries {
            let show_id = if let Some(id) = created_shows.get(normalized_title) {
                id.clone()
            } else if let Some(existing) = tv_show::find_by_title_and_library(
                &mut self.conn,
                normalized_title,
                library_id.clone(),
            )
            .await?
            {
                let id = existing.id;
                created_shows.insert(normalized_title.clone(), id.clone());
                id
            } else {
                let id = ShowId::new();
                sqlx::query(
                    "INSERT INTO tv_shows (id, library_id, title, title_key, provider_id, provider, \
                         poster_url, overview, year, content_rating, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, NULL, NULL, NULL, ?7, ?8)",
                )
                .bind(&id)
                .bind(library_id)
                .bind(original_title)
                .bind(normalized_title)
                .bind(None::<&str>)
                .bind(None::<&str>)
                .bind(now)
                .bind(now)
                .execute(&mut self.conn)
                .await?;
                created_shows.insert(normalized_title.clone(), id.clone());
                id
            };

            let sid = if let Some(s) = tv_season::find_by_show_id_and_season_number(
                &mut self.conn,
                show_id.clone(),
                *season_num,
            )
            .await?
            {
                s.id
            } else {
                let season_id = SeasonId::new();
                sqlx::query(
                    "INSERT INTO tv_seasons (id, show_id, season_number, provider_id, \
                         poster_url, overview, name, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, NULL, NULL, NULL, ?5, ?6)",
                )
                .bind(&season_id)
                .bind(&show_id)
                .bind(*season_num)
                .bind(None::<&str>)
                .bind(now)
                .bind(now)
                .execute(&mut self.conn)
                .await?;
                season_id
            };
            map.insert((normalized_title.clone(), *season_num), sid);
        }

        Ok(map)
    }
    pub(super) async fn execute_create_user_with_profile(
        &mut self,
        user: &NewUser,
        profile: &NewProfile,
        profile_id: &ProfileId,
        first_only: bool,
    ) -> Result<u64, WriteError> {
        // The writer holds the transaction through both inserts. Zero rows
        // means another registration already won, including in this batch.
        if first_only
            && sqlx::query_scalar!(r#"SELECT COUNT(*) AS "count!: i64" FROM users"#)
                .fetch_one(&mut self.conn)
                .await?
                > 0
        {
            return Ok(0);
        }
        let is_admin: i64 = if user.is_admin { 1 } else { 0 };
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, display_name, is_admin, \
                 created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )
        .bind(&profile.user_id)
        .bind(&user.username)
        .bind(&user.password_hash)
        .bind(user.display_name.as_deref())
        .bind(is_admin)
        .bind(user.created_at)
        .bind(user.updated_at)
        .execute(&mut self.conn)
        .await?;

        sqlx::query(
            "INSERT INTO profiles (id, user_id, display_name, kind, avatar_key, \
                 max_content_rating, created_at, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )
        .bind(profile_id)
        .bind(&profile.user_id)
        .bind(&profile.display_name)
        .bind(profile.kind.as_str())
        .bind(profile.avatar_key.as_deref())
        .bind(profile.max_content_rating.as_deref())
        .bind(profile.created_at)
        .bind(profile.updated_at)
        .execute(&mut self.conn)
        .await?;

        Ok(2)
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn execute_update_user_with_profile(
        &mut self,
        user_id: &UserId,
        display_name: Option<&str>,
        is_admin: bool,
        pin_hash: Option<&str>,
        profile_id: &ProfileId,
        profile_display_name: &str,
        profile_kind: ProfileKind,
        profile_avatar_key: Option<&str>,
        profile_max_content_rating: Option<&str>,
    ) -> Result<u64, WriteError> {
        let is_admin: i64 = if is_admin { 1 } else { 0 };
        let now = crate::util::now_secs()?;

        let users = sqlx::query(
            "UPDATE users SET display_name = ?1, is_admin = ?2, pin_hash = ?3, updated_at = ?4 \
             WHERE id = ?5",
        )
        .bind(display_name)
        .bind(is_admin)
        .bind(pin_hash)
        .bind(now)
        .bind(user_id)
        .execute(&mut self.conn)
        .await?;
        if users.rows_affected() == 0 {
            return Err(WriteError::Repository(ModelError::UserNotFound(
                user_id.to_string(),
            )));
        }

        let profiles = sqlx::query(
            "UPDATE profiles SET display_name = ?1, kind = ?2, avatar_key = ?3, \
                 max_content_rating = ?4, updated_at = ?5 \
             WHERE id = ?6",
        )
        .bind(profile_display_name)
        .bind(profile_kind.as_str())
        .bind(profile_avatar_key)
        .bind(profile_max_content_rating)
        .bind(now)
        .bind(profile_id)
        .execute(&mut self.conn)
        .await?;
        if profiles.rows_affected() == 0 {
            return Err(WriteError::Repository(ModelError::ProfileNotFound(
                profile_id.to_string(),
            )));
        }

        Ok(2)
    }
}
