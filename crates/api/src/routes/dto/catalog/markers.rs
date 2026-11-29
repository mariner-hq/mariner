use super::*;

/// Body for `PUT /items/{id}/markers` — manual intro/credits override.
/// Per kind: `{...}` sets the manual marker, `null` clears it (restoring the
/// automatic embedded/detection markers), absent leaves it untouched. The
/// outer `Option` is the presence tri-state: `None` = the key was absent
/// (leave), `Some(None)` = explicit `null` (clear), `Some(Some(t))` = set — a
/// single-kind request must never touch the other kind's manual layer (H5).
#[derive(Debug, ToSchema)]
pub struct UpdateMarkersRequest {
    /// `null` clears the manual intro; absent leaves it untouched.
    pub intro: Option<Option<MarkerTimesDto>>,
    /// `null` clears the manual credits; absent leaves them untouched.
    pub credits: Option<Option<MarkerTimesDto>>,
}

impl<'de> Deserialize<'de> for UpdateMarkersRequest {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Raw {
            #[serde(default, deserialize_with = "deserialize_some")]
            intro: Option<Option<MarkerTimesDto>>,
            #[serde(default, deserialize_with = "deserialize_some")]
            credits: Option<Option<MarkerTimesDto>>,
        }
        let raw = Raw::deserialize(deserializer)?;
        Ok(UpdateMarkersRequest {
            intro: raw.intro,
            credits: raw.credits,
        })
    }
}

/// `deserialize_with` helper: turns the field into `Option<T>` where `None`
/// means "the key was absent" (serde's `default`) — so the inner `Option`
/// can carry the explicit `null`/value distinction (H5 tri-state).
fn deserialize_some<'de, T, D>(deserializer: D) -> Result<Option<T>, D::Error>
where
    T: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Deserialize::deserialize(deserializer).map(Some)
}

/// One failed (show, season) analysis for the markers-status response — the
/// admin's list of what needs investigation (plan B.3.3, D-7).
#[derive(Debug, Serialize, ToSchema)]
pub struct FailedMarkerAnalysisDto {
    pub show_id: String,
    pub season_id: String,
    pub show_name: Option<String>,
    pub season_number: Option<i64>,
    pub episode_count: i64,
    pub attempt_count: i64,
    pub last_error: Option<String>,
    pub analyzed_at: Option<i64>,
}

impl FailedMarkerAnalysisDto {
    pub fn from_row(r: &mariner_core::FailedAnalysisRow) -> Self {
        Self {
            show_id: r.show_id.to_string(),
            season_id: r.season_id.to_string(),
            show_name: r.show_name.clone(),
            season_number: r.season_number,
            episode_count: r.episode_count,
            attempt_count: r.attempt_count,
            last_error: r.last_error.clone(),
            analyzed_at: r.analyzed_at,
        }
    }
}

/// Body for the manual marker-analysis sweep trigger (admin action, plan B.3.3).
#[derive(Debug, Deserialize, ToSchema)]
pub struct AnalyzeMarkersRequest {
    /// Restrict the pass to one library; absent/null = every library.
    #[serde(default)]
    pub library_id: Option<String>,
    /// Reset the retry gate of failed seasons and force re-analysis — the
    /// only way to auto-re-try past the hard ceiling (D-7).
    #[serde(default)]
    pub force_failed: bool,
}

/// Result of an admin marker-analysis sweep (plan B.3.3).
#[derive(Debug, Serialize, ToSchema)]
pub struct AnalyzeMarkersResponse {
    /// Library the pass was scoped to; null = every library.
    pub library_id: Option<String>,
    /// Candidate seasons (probed ≥ min_episodes) — the pass's target set.
    pub total_pending: usize,
    /// Tasks accepted by the worker pool.
    pub enqueued: usize,
    /// Tasks dropped because the pool was saturated — run the pass again later.
    pub dropped: usize,
}

impl AnalyzeMarkersResponse {
    pub fn from_sweep(library_id: Option<String>, candidates: usize, enqueued: usize) -> Self {
        Self {
            library_id,
            total_pending: candidates,
            enqueued,
            dropped: candidates.saturating_sub(enqueued),
        }
    }
}
