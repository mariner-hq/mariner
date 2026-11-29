use super::*;

/// Seed a collection owned by a user with sensible defaults.
pub async fn seed_collection(
    handle: &crate::write_actor::WriteActorHandle,
    owner_user_id: &UserId,
    name: &str,
) -> Collection {
    let now = now_secs();
    collection::insert(
        handle,
        &NewCollection::builder()
            .name(name)
            .owner_user_id(owner_user_id.clone())
            .created_at(now)
            .updated_at(now)
            .build()
            .expect("seed_collection: builder must not fail"),
    )
    .await
    .expect("seed_collection: insert must succeed")
}
