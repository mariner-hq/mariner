use super::*;

/// Seed a smart playlist owned by a user with sensible defaults.
///
/// Both `rules` and `sorts` default to `None` (match everything, engine-default
/// sort order).
pub async fn seed_smart_playlist(
    handle: &crate::write_actor::WriteActorHandle,
    name: &str,
    owner_user_id: &UserId,
) -> SmartPlaylist {
    let now = now_secs();
    smart_playlist::insert(
        handle,
        &NewSmartPlaylist::builder()
            .owner_user_id(owner_user_id.clone())
            .name(name)
            .rules(None)
            .sorts(None)
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("seed_smart_playlist: builder must not fail"),
    )
    .await
    .expect("seed_smart_playlist: insert must succeed")
}
