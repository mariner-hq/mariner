//! Boot-time materialization of the compiled canonical genre catalog.
//!
//! This is reference-data seeding before the serial writer starts; it lives in
//! the write-actor module because all write SQL is owned there.

use crate::GenreId;
use crate::models::ModelError;
use mariner_types::GENRE_CONCEPTS;
use sqlx::SqlitePool;

/// Materialize/refresh every compiled catalog concept inside one transaction.
/// Idempotent: existing rows keep their UUID; a changed canonical English name
/// updates in place. Open-tail provider genres are left untouched.
pub async fn sync_genre_catalog(pool: &SqlitePool) -> Result<(), ModelError> {
    let now = crate::util::now_secs()?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    for concept in GENRE_CONCEPTS {
        let existing: Option<String> = sqlx::query_scalar("SELECT id FROM genres WHERE key = ?1")
            .bind(concept.key)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
        match existing {
            Some(id) => {
                sqlx::query(
                    "UPDATE genres SET name = ?1, updated_at = ?2 \
                     WHERE id = ?3 AND name != ?1",
                )
                .bind(concept.name)
                .bind(now)
                .bind(&id)
                .execute(&mut *tx)
                .await
                .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
            }
            None => {
                let id = GenreId::new();
                sqlx::query(
                    "INSERT INTO genres (id, key, name, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                )
                .bind(id.as_str())
                .bind(concept.key)
                .bind(concept.name)
                .bind(now)
                .bind(now)
                .execute(&mut *tx)
                .await
                .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
            }
        }
    }
    tx.commit()
        .await
        .map_err(|e| ModelError::DatabaseError(e.to_string()))?;
    Ok(())
}
