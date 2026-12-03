use super::*;

/// Owned by a user, with `rules` and `sorts` left `None` (match everything,
/// engine-default sort).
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
