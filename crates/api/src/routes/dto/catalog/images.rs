use super::*;

/// Encoded image bytes in the response media type.
#[derive(ToSchema)]
#[schema(value_type = String, format = Binary)]
pub struct ArtworkBytes(pub Vec<u8>);

#[derive(serde::Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ArtworkSize {
    Thumb,
}

/// One artwork variant of an item — the art picker's grid.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ImageVariantResponse {
    pub id: String,
    /// "poster" | "backdrop" | "still" | …
    pub kind: String,
    /// Provider that sourced the variant ("tmdb" / "tvdb" / "nfo" / …).
    pub provider: String,
    /// Local route serving this exact variant through the image cache.
    pub url: String,
    /// Width in pixels, when the provider reports it.
    pub width: Option<i64>,
    /// Height in pixels, when the provider reports it.
    pub height: Option<i64>,
    /// Language of the artwork, if scoped.
    pub language: Option<String>,
    /// Provider artwork score (TVDb) — drives best-of-kind ordering.
    pub score: Option<f64>,
    /// Whether a cached copy is on disk right now.
    pub cached: bool,
    /// True when this variant is what the detail pages show for its kind
    /// (the provider's best-of-kind row; a user override makes none selected).
    pub selected: bool,
}

impl ImageVariantResponse {
    /// Build from a domain image row; `selected` is set by the route from the
    /// best-of-kind lookup (the row the proxy serves when no override exists).
    pub fn from_image(img: &MediaImage, item_id: &ItemId, selected: bool) -> Self {
        ImageVariantResponse {
            id: img.id.to_string(),
            kind: img.kind.clone(),
            provider: img.provider.clone(),
            url: format!("/api/v1/items/{}/images/variant/{}", item_id, img.id),
            width: img.width,
            height: img.height,
            language: img.language.clone(),
            score: img.score,
            cached: img.cached_at.is_some(),
            selected,
        }
    }
}
