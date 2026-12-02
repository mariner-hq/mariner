use super::*;

/// Seed a scheduled task with an hourly interval.
pub async fn seed_scheduled_task(
    handle: &crate::write_actor::WriteActorHandle,
    kind: &str,
    subject: Option<&str>,
) -> crate::models::ScheduledTask {
    let now = now_secs();
    let schedule = serde_json::to_string(&crate::models::ScheduleSpec::Interval { seconds: 3600 })
        .expect("seed_scheduled_task: schedule serializes");
    crate::models::scheduled_task::insert(
        handle,
        &crate::models::NewScheduledTask {
            id: crate::ScheduledTaskId::new(),
            kind: kind.to_owned(),
            subject: subject.map(str::to_owned),
            config: "{}".to_owned(),
            schedule,
            enabled: true,
            next_run_at: Some(now + 3600),
            created_at: now,
            updated_at: now,
        },
    )
    .await
    .expect("seed_scheduled_task: insert must succeed")
}

/// Seed an activity-feed entry with explicit values.
///
/// `id` is auto-generated (UUID v7). Every field is caller-supplied — no
/// defaults beyond the id.
pub async fn seed_activity_feed_entry(
    pool: &SqlitePool,
    event_name: &str,
    event_data: &str,
    created_at: i64,
) -> ActivityFeedEntry {
    activity_feed::insert(
        pool,
        &NewActivityFeedEntry {
            id: ActivityFeedId::new(),
            event_name: event_name.to_owned(),
            event_data: event_data.to_owned(),
            created_at,
            user_id: None,
        },
    )
    .await
    .expect("seed_activity_feed_entry: insert must succeed")
}

/// Seed a webhook configuration.
///
/// `id` is auto-generated (UUID v7). `created_at` defaults to `now_secs`.
/// The repo always inserts `enabled = 1` — no additional `enabled` field
/// exists on the input struct.
pub async fn seed_webhook_config(
    handle: &crate::write_actor::WriteActorHandle,
    url: &str,
    event_filter: &[&str],
    created_by: &UserId,
) -> WebhookConfig {
    let now = now_secs();
    webhook_config::insert(
        handle,
        &NewWebhookConfig::from_event_types(
            WebhookConfigId::new(),
            url.to_owned(),
            event_filter.iter().map(|s| s.to_string()).collect(),
            created_by.clone(),
            now,
        ),
    )
    .await
    .expect("seed_webhook_config: insert must succeed")
}
