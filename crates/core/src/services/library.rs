//! Library service — library list/detail with item counts (ADR-022).

use crate::domain::LibraryId;
use crate::models::library;
use crate::models::media_item;
use crate::models::Library;
use crate::parental::ContentRestriction;
use crate::services::ServiceError;
use sqlx::SqlitePool;

/// A library paired with the number of media items it contains.
#[derive(Debug, Clone)]
pub struct LibraryWithCount {
    /// The library row.
    pub library: Library,
    /// Number of media items in the library.
    pub item_count: i64,
}

/// Library capability: list all libraries and fetch a single library,
/// each with its item count.
#[derive(Clone)]
pub struct LibraryService {
    pool: SqlitePool,
}

impl LibraryService {
    /// Create a library service backed by the given pool.
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Return all libraries ordered by name, each with its item count.
    pub async fn list_all(&self) -> Result<Vec<LibraryWithCount>, ServiceError> {
        let libraries = library::find_all(&self.pool).await?;
        let ids: Vec<LibraryId> = libraries.iter().map(|l| l.id.clone()).collect();
        let counts = media_item::counts_by_library_ids(&self.pool, &ids).await?;

        Ok(libraries
            .into_iter()
            .map(|library| LibraryWithCount {
                item_count: counts.get(&library.id).copied().unwrap_or(0),
                library,
            })
            .collect())
    }

    /// Fetch a single library with its item count.
    pub async fn get_by_id(
        &self,
        id: LibraryId,
        restriction: Option<&ContentRestriction>,
    ) -> Result<LibraryWithCount, ServiceError> {
        let library = library::find_by_id(&self.pool, id.clone()).await?;
        let item_count = media_item::count_by_library_id(&self.pool, id, restriction).await?;
        Ok(LibraryWithCount {
            library,
            item_count,
        })
    }
}
