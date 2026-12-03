/// `event_types` holds the raw JSON array text — callers parse it via
/// [`Self::parsed_event_types`]. Keeping it raw leaves the repo a dumb typed
/// pass-through and the JSON contract in one place (the service).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct WebhookConfig {
    pub id: crate::WebhookConfigId,
    pub url: String,
    pub event_types: String,
    pub created_by: crate::UserId,
    pub created_at: i64,
    pub enabled: bool,
}

impl WebhookConfig {
    /// A malformed row (every write goes through
    /// `NewWebhookConfig::from_event_types`) yields an empty list, so a corrupt
    /// config delivers nothing rather than erroring the whole bus.
    pub fn parsed_event_types(&self) -> Vec<String> {
        serde_json::from_str::<Vec<String>>(&self.event_types).unwrap_or_else(|e| {
            tracing::warn!(
                config_id = %self.id,
                error = %e,
                "malformed webhook event_types JSON — config will receive no events"
            );
            Vec::new()
        })
    }
}

#[derive(Debug, Clone)]
pub struct NewWebhookConfig {
    pub id: crate::WebhookConfigId,
    pub url: String,
    pub event_types: String,
    pub created_by: crate::UserId,
    pub created_at: i64,
}

impl NewWebhookConfig {
    pub fn from_event_types(
        id: crate::WebhookConfigId,
        url: String,
        event_types: Vec<String>,
        created_by: crate::UserId,
        created_at: i64,
    ) -> Self {
        Self {
            id,
            url,
            event_types: serde_json::to_string(&event_types).unwrap_or_else(|_| "[]".to_owned()),
            created_by,
            created_at,
        }
    }
}
