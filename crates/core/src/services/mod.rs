//! Application services — the use-case layer between HTTP handlers and
//! repositories (ADR-021, ADR-022, ADR-027).
//!
//! Dependency direction: `api` → `services` → `models` (repositories).
//! Handlers coordinate requests and map results to DTOs; services implement
//! use cases, coordinate repositories, and own business rules. Each service
//! represents exactly one business capability (ADR-027).

pub mod browse;
pub mod enrichment;
pub mod error;
pub mod genre;
pub mod library;
pub mod person;
pub mod playback;
pub mod probe;
pub mod search;
pub mod smart_playlist;

pub use browse::{BrowseService, EnrichedItem, PaginatedItemsResult};
pub use enrichment::{
    EnrichmentError, EnrichmentFailure, EnrichmentQueue, EnrichmentReport, EnrichmentService,
};
pub use error::ServiceError;
pub use genre::{GenreService, GenreWithCount};
pub use library::{LibraryService, LibraryWithCount};
pub use person::{PersonService, PersonWithCount};
pub use playback::{PlaybackService, PositionUpdate};
pub use probe::{ProbeBatchReport, ProbeFailure, ProbeInput, ProbeService};
pub use search::SearchService;
pub use smart_playlist::SmartPlaylistService;
