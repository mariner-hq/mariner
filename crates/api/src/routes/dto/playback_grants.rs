use mariner_core::{ItemId, services::playback_grants::IssuedGrant};
use serde::Serialize;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
pub struct PlaybackGrantResponse {
    /// Management identifier, never accepted as a media credential.
    grant_id: String,
    /// Relative secret URL for this server only. Never log or persist it.
    playback_url: String,
    renew_after_seconds: u64,
    expires_in_seconds: u64,
}

impl PlaybackGrantResponse {
    pub fn new(item: &ItemId, grant: IssuedGrant, interval: u64) -> Self {
        let anchor = grant.start_seconds;
        Self {
            grant_id: grant.id.to_string(),
            playback_url: format!(
                "/api/v1/items/{item}/playback-stream?grant={}&start_seconds={anchor}",
                grant.secret
            ),
            renew_after_seconds: interval,
            expires_in_seconds: grant.expires_in,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct PlaybackRenewalResponse {
    renew_after_seconds: u64,
    expires_in_seconds: u64,
}

impl PlaybackRenewalResponse {
    pub fn new(interval: u64, lifetime: u64) -> Self {
        Self {
            renew_after_seconds: interval,
            expires_in_seconds: lifetime,
        }
    }
}
