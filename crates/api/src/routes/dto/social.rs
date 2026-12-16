use mariner_core::services::{
    PartyChatKind, PartyChatMessage, PartyState, PartySummary, PartyTransportView, PartyView,
};
use serde::Serialize;
use utoipa::ToSchema;
/// A party participant as shown in seat lists and transport events.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PartyMemberDto {
    pub(crate) user_id: String,
    pub(crate) display_name: String,
    pub(crate) avatar_key: Option<String>,
}

/// One seat (one user) in the party's seat stack.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PartySeatDto {
    pub(crate) user_id: String,
    pub(crate) display_name: String,
    pub(crate) avatar_key: Option<String>,
    pub(crate) ready: bool,
    /// Whether at least one of the user's party-SSE connections is live.
    pub(crate) connected: bool,
}

/// The shared HLS session a Live party streams from (players attach to it).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PartySessionDto {
    pub(crate) session_id: String,
    /// Media-time window anchor: media time 0 == this content position.
    pub(crate) session_start_seconds: f64,
    pub(crate) tier_names: Vec<String>,
    /// Party-selected embedded bitmap subtitle track burned into the shared
    /// stream, or null when no track is burned in.
    pub(crate) subtitle_track_id: Option<String>,
}

/// The authoritative transport snapshot — the server clock clients sync to.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PartyTransportDto {
    pub(crate) playing: bool,
    pub(crate) position_seconds: f64,
    pub(crate) paused_by: Option<PartyMemberDto>,
    pub(crate) session: Option<PartySessionDto>,
}

impl PartyTransportDto {
    fn from_view(view: &PartyTransportView) -> Self {
        Self {
            playing: view.playing,
            position_seconds: view.position_seconds,
            paused_by: view.paused_by.as_ref().map(|m| PartyMemberDto {
                user_id: m.user_id.to_string(),
                display_name: m.display_name.clone(),
                avatar_key: m.avatar_key.clone(),
            }),
            session: view.session.as_ref().map(|s| PartySessionDto {
                session_id: s.session_id.clone(),
                session_start_seconds: s.session_start_seconds,
                tier_names: s.tier_names.clone(),
                subtitle_track_id: s.subtitle_track_id.as_ref().map(ToString::to_string),
            }),
        }
    }
}

/// One room-chat entry — a text message or a reaction emoji. Shared by the
/// SSE `party.chat` payload (client-authored typing in `party-types.ts`) and
/// the detail's `recent_chat` backfill. Throw-away: dies with the room.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct PartyChatMessageDto {
    /// The room's monotonic message counter — the single order source.
    pub(crate) id: u64,
    /// "text" or "reaction".
    pub(crate) kind: String,
    pub(crate) user_id: String,
    pub(crate) display_name: String,
    pub(crate) avatar_key: Option<String>,
    pub(crate) body: String,
}

impl PartyChatMessageDto {
    pub(crate) fn from_message(message: &PartyChatMessage) -> Self {
        Self {
            id: message.id,
            kind: match message.kind {
                PartyChatKind::Text => "text",
                PartyChatKind::Reaction => "reaction",
            }
            .to_string(),
            user_id: message.user_id.to_string(),
            display_name: message.display_name.clone(),
            avatar_key: message.avatar_key.clone(),
            body: message.body.clone(),
        }
    }
}

/// Full party detail — lobby state, seats, and (when Live) the transport.
#[derive(Debug, Serialize, ToSchema)]
pub struct PartyDetailResponse {
    pub(crate) id: String,
    pub(crate) item_id: String,
    pub(crate) item_title: String,
    /// Artwork proxy URL (placeholder-safe — the proxy 302s when absent).
    pub(crate) poster_url: String,
    pub(crate) state: String,
    pub(crate) created_by: PartyMemberDto,
    pub(crate) seats: Vec<PartySeatDto>,
    pub(crate) transport: Option<PartyTransportDto>,
    pub(crate) duration_seconds: f64,
    /// The room's recent chat (bounded ring) — (re)join backfill; the player
    /// renders it, the lobby ignores it.
    pub(crate) recent_chat: Vec<PartyChatMessageDto>,
}

impl PartyDetailResponse {
    pub(crate) fn from_view(view: &PartyView) -> Self {
        Self {
            id: view.id.to_string(),
            item_id: view.item_id.to_string(),
            item_title: view.item_title.clone(),
            poster_url: format!("/api/v1/items/{}/images/poster", view.item_id),
            state: state_string(view.state),
            created_by: PartyMemberDto {
                user_id: view.created_by.user_id.to_string(),
                display_name: view.created_by.display_name.clone(),
                avatar_key: view.created_by.avatar_key.clone(),
            },
            seats: view
                .seats
                .iter()
                .map(|s| PartySeatDto {
                    user_id: s.user_id.to_string(),
                    display_name: s.display_name.clone(),
                    avatar_key: s.avatar_key.clone(),
                    ready: s.ready,
                    connected: s.connected,
                })
                .collect(),
            transport: view.transport.as_ref().map(PartyTransportDto::from_view),
            duration_seconds: view.duration_seconds,
            recent_chat: view
                .recent_chat
                .iter()
                .map(PartyChatMessageDto::from_message)
                .collect(),
        }
    }
}

/// One row of the party list (nav dropdown / item-page "join" affordance).
#[derive(Debug, Serialize, ToSchema)]
pub struct PartySummaryResponse {
    pub(crate) id: String,
    pub(crate) item_id: String,
    pub(crate) item_title: String,
    pub(crate) poster_url: String,
    pub(crate) state: String,
    pub(crate) seat_count: usize,
    pub(crate) created_by_name: String,
    pub(crate) created_by_avatar_key: Option<String>,
}

impl PartySummaryResponse {
    pub(crate) fn from_summary(summary: &PartySummary) -> Self {
        Self {
            id: summary.id.to_string(),
            item_id: summary.item_id.to_string(),
            item_title: summary.item_title.clone(),
            poster_url: format!("/api/v1/items/{}/images/poster", summary.item_id),
            state: state_string(summary.state),
            seat_count: summary.seat_count,
            created_by_name: summary.created_by_name.clone(),
            created_by_avatar_key: summary.created_by_avatar_key.clone(),
        }
    }
}

fn state_string(state: PartyState) -> String {
    match state {
        PartyState::Lobby => "lobby".to_string(),
        PartyState::Live => "live".to_string(),
    }
}
