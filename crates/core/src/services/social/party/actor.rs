//! Party actor.

use super::*;

/// Who is acting: the authenticated user plus the restriction from their auth
/// session (PIN override included), exactly as the stream routes build it.
#[derive(Debug, Clone)]
pub struct PartyActor {
    pub user_id: UserId,
    pub is_admin: bool,
    /// The viewer profile's display name — the party identity source.
    pub display_name: String,
    /// The viewer profile's avatar key — carried into the seat snapshot.
    pub avatar_key: Option<String>,
    pub restriction: Option<ContentRestriction>,
}

/// Everything a mint/re-mint needs, captured under the room lock so the
/// ffmpeg await runs lock-free.
#[derive(Clone)]
pub(super) struct MintSpec {
    pub(super) item_id: ItemId,
    pub(super) party_id: PartyId,
    /// The member the session is minted under (technical owner).
    pub(super) owner: UserId,
    pub(super) owner_is_admin: bool,
    pub(super) owner_restriction: Option<ContentRestriction>,
    /// Last-known content duration (0 before the first mint), used to cap
    /// re-mint anchors so a session leaves at least the end runway of content.
    pub(super) duration_seconds: f64,
    /// Party-selected bitmap subtitle track burned into the shared session.
    pub(super) subtitle_track_id: Option<SubtitleId>,
}

impl MintSpec {
    /// Sessions are keyed to the party, never the starter: the per-user permit
    /// and same-client replacement both use this id.
    fn client_key(&self) -> String {
        party_permit_key(&self.party_id)
    }

    pub(super) fn options(&self, start_seconds: f64) -> HlsSessionOptions {
        HlsSessionOptions {
            audio_index: None,
            start_seconds,
            client_id: Some(self.client_key()),
            party_id: Some(self.party_id.clone()),
            per_user_permit_key: Some(self.client_key()),
            subtitle_track_id: self.subtitle_track_id.clone(),
            hdr: false,
        }
    }
}
