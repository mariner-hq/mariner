//! Party actor.

use super::*;

/// Who is acting: the authenticated user plus the restriction
/// derived from their auth session (PIN override included) — exactly what the
/// stream/HLS routes build from `AuthUser`.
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

/// Everything a mint/re-mint of the shared session needs, captured under the
/// room lock so the ffmpeg await runs lock-free.
#[derive(Clone)]
pub(super) struct MintSpec {
    pub(super) item_id: ItemId,
    pub(super) party_id: PartyId,
    /// The member the session is minted under (technical owner).
    pub(super) owner: UserId,
    pub(super) owner_is_admin: bool,
    pub(super) owner_restriction: Option<ContentRestriction>,
    /// The room's last-known content duration (from the previous mint
    /// response); 0 before the first mint. Used to cap re-mint anchors so a
    /// session never starts with less than `PARTY_MINT_END_RUNWAY_S` of
    /// content left (a zero-runway mint produces no segments and stalls
    /// every member at loading).
    pub(super) duration_seconds: f64,
}

impl MintSpec {
    /// Party sessions are keyed to the party, never to the starter: the
    /// per-user permit and same-client replacement both use this id.
    fn client_key(&self) -> String {
        party_permit_key(&self.party_id)
    }

    pub(super) fn options(&self, start_seconds: f64) -> HlsSessionOptions {
        HlsSessionOptions {
            start_seconds,
            client_id: Some(self.client_key()),
            party_id: Some(self.party_id.clone()),
            per_user_permit_key: Some(self.client_key()),
        }
    }
}
