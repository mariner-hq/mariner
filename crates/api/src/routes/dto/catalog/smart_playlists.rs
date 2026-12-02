use super::*;

/// A smart playlist as exposed over the API.
///
/// `rules` is the saved typed filter tree — the same recursive `FilterNode`
/// shape sent in the request — so the API is a faithful pass-through of the
/// saved-query contract.
#[derive(Debug, Serialize, ToSchema)]
pub struct SmartPlaylistResponse {
    pub id: String,
    pub name: String,
    /// The saved filter tree, or `null` for a match-everything playlist.
    #[schema(value_type = Value)]
    pub rules: Option<FilterNode>,
    /// Ordered sort tokens (`rating_desc,title_asc`); `null` means the engine
    /// default (title ascending).
    pub sorts: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl SmartPlaylistResponse {
    /// Build a `SmartPlaylistResponse` from a domain smart playlist.
    pub fn from_playlist(playlist: &SmartPlaylist) -> Self {
        SmartPlaylistResponse {
            id: playlist.id.to_string(),
            name: playlist.name.clone(),
            // The row is decoded to a typed `FilterNode` at the DB boundary,
            // so the response serializes it without re-parsing stored JSON.
            rules: playlist.rules.0.clone(),
            sorts: playlist.sorts.as_ref().map(ToString::to_string),
            created_at: playlist.created_at,
            updated_at: playlist.updated_at,
        }
    }
}
