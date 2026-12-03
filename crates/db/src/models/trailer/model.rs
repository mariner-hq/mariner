use crate::TrailerId;

/// The shared row shape of the three trailer tables; only the owner key column
/// differs.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Trailer {
    pub id: TrailerId,
    pub provider: String,
    pub provider_key: String,
    pub name: Option<String>,
    pub url: Option<String>,
    pub site: Option<String>,
    pub kind: Option<String>,
    /// 1 when the studio marked it official.
    pub is_official: Option<i64>,
    pub language: Option<String>,
    /// Unix seconds.
    pub published_at: Option<i64>,
}
