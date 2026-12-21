use super::*;

/// A library as exposed over the API — does not include internal-only fields.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct LibraryResponse {
    pub id: String,
    pub name: String,
    pub r#type: String,
    /// Root folder on the server filesystem; `""` means unset (pre-1.0 rows).
    pub path: String,
    /// Content/matching language (normalized ISO 639-1 code, e.g. `ar`);
    /// `null` inherits the server-wide metadata-language fallback.
    pub language: Option<String>,
    /// Unix seconds of the last completed scan; `null` = never scanned.
    pub last_scan_at: Option<i64>,
    /// `"idle"` or `"scanning"` — persisted so it survives SSE reconnects.
    pub scan_status: String,
    /// `"idle" | "running" | "done"` — background enrichment lifecycle,
    /// persisted so the admin cards converge without SSE (server authority).
    pub enrichment_status: String,
    /// Final counters of the last completed enrichment run (item-only).
    pub enrichment_done: i64,
    pub enrichment_total: i64,
    pub enrichment_failed: i64,
    /// Final episodes-written count of the last completed enrichment run — the
    /// real signal for show-first (TV) runs, whose item counters stay 0 (D7).
    pub enrichment_episodes_written: i64,
    /// `"idle" | "running" | "done"` — background probe lifecycle.
    pub probe_status: String,
    /// Final counters of the last completed probe run.
    pub probe_done: i64,
    pub probe_total: i64,
    pub probe_failed: i64,
    pub item_count: i64,
    /// Whether background trickplay sprite generation is enabled for this library.
    pub trickplay_enabled: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// One library's "recently added" home row.
#[derive(Debug, Serialize, ToSchema)]
pub struct HomeLibraryRowResponse {
    /// The library this row belongs to (its name titles the row in the UI).
    pub library: LibraryResponse,
    /// The library's newest presentable entries (metadata + art), newest
    /// first. Empty rows are omitted from the response.
    #[schema(required)]
    pub recently_added: Vec<LibraryItemResponse>,
}

impl HomeLibraryRowResponse {
    /// Build a home row from the composed library DTO and its mapped entries.
    pub fn from_parts(library: LibraryResponse, recently_added: Vec<LibraryItemResponse>) -> Self {
        HomeLibraryRowResponse {
            library,
            recently_added,
        }
    }
}

impl LibraryResponse {
    /// Build a `LibraryResponse` from a domain library and its item count.
    ///
    /// Centralises the domain-to-DTO mapping so handlers don't repeat the
    /// field-by-field assignment.
    pub fn from_library(lib: &Library, item_count: i64) -> Self {
        LibraryResponse {
            id: lib.id.to_string(),
            name: lib.name.clone(),
            r#type: lib.r#type.as_str().to_owned(),
            path: lib.path.clone(),
            language: lib.language.clone(),
            last_scan_at: lib.last_scan_at,
            scan_status: lib.scan_status.as_str().to_owned(),
            enrichment_status: lib.enrichment_status.as_str().to_owned(),
            enrichment_done: lib.enrichment_done,
            enrichment_total: lib.enrichment_total,
            enrichment_failed: lib.enrichment_failed,
            enrichment_episodes_written: lib.enrichment_episodes_written,
            probe_status: lib.probe_status.as_str().to_owned(),
            probe_done: lib.probe_done,
            probe_total: lib.probe_total,
            probe_failed: lib.probe_failed,
            item_count,
            trickplay_enabled: lib.trickplay_enabled,
            created_at: lib.created_at,
            updated_at: lib.updated_at,
        }
    }
}

/// A media folder found on the server filesystem during setup.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DetectedFolderResponse {
    /// Absolute path of the folder.
    pub path: String,
    /// Guessed library type (`movie`/`tv`/`music`/`other`).
    pub r#type: String,
    /// Sum of sizes of files matching the type's extensions (bytes).
    pub size_bytes: i64,
    /// Number of files matching the type's extensions (capped).
    pub item_count: i64,
}

impl DetectedFolderResponse {
    /// Build a `DetectedFolderResponse` from a core `DetectedFolder`.
    pub fn from_detected(folder: &DetectedFolder) -> Self {
        DetectedFolderResponse {
            path: folder.path.clone(),
            r#type: folder.r#type.as_str().to_owned(),
            size_bytes: folder.size_bytes,
            item_count: folder.item_count,
        }
    }
}

/// Response body for `POST /libraries/{id}/scan`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ScanAcceptedResponse {
    /// The library whose scan pipeline was started.
    pub library_id: String,
}

impl ScanAcceptedResponse {
    /// Build the accepted-scan DTO from the parsed library id.
    pub fn new(library_id: String) -> Self {
        ScanAcceptedResponse { library_id }
    }
}
