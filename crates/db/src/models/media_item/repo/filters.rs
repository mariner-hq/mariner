//! MediaItem repository — filters.

use super::*;

/// Search non-episode media items by title or person-name substring,
/// optionally filtered by library type.
///
/// Push a grant filter for the given table alias:
/// `AND {alias}.library_id IN (…)`. Pushes nothing for `None` (admins) and
/// `AND {alias}.library_id IN (SELECT 1 WHERE 0)` for an empty grant set (a
/// standard user with no grants sees nothing).
///
/// Shared by every cross-library content query (search/genre/person) so the
/// grant filter is applied once, consistently.
pub fn push_library_filter(
    builder: &mut QueryBuilder<Sqlite>,
    allowed: Option<&[LibraryId]>,
    alias: &str,
) {
    let Some(ids) = allowed else { return };
    builder.push(" AND ");
    builder.push(alias);
    builder.push(".library_id IN (");
    push_id_list(builder, ids);
    builder.push(")");
}

/// Push `?, ?, …` (or `SELECT 1 WHERE 0` for the empty set) — the id-list
/// body shared by [`push_library_filter`] and [`push_show_library_filter`].
pub fn push_id_list(builder: &mut QueryBuilder<Sqlite>, ids: &[LibraryId]) {
    if ids.is_empty() {
        builder.push("SELECT 1 WHERE 0");
        return;
    }
    for (i, id) in ids.iter().enumerate() {
        if i > 0 {
            builder.push(", ");
        }
        builder.push_bind(id.to_string());
    }
}

/// Push a grant filter for a TV-show query: `AND ts.library_id IN (…)`
/// — `tv_shows` carries its `library_id` directly, so a show is visible when
/// its own library is granted.
pub fn push_show_library_filter(builder: &mut QueryBuilder<Sqlite>, allowed: Option<&[LibraryId]>) {
    let Some(ids) = allowed else { return };
    builder.push(" AND ts.library_id IN (");
    push_id_list(builder, ids);
    builder.push(")");
}
