//! MediaItem repository — filters.

use super::*;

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

/// Presentability predicate for a media-item query: an item is
/// presentable when it has a `media_metadata` row that is not a bare fallback
/// (a `fallback` row whose title is empty), or when a title override rescues it
/// (even with no provider row). Non-presentable items are hidden from every
/// user-facing listing.
///
/// Self-contained — it only needs the item alias `mi`, so callers need not
/// have joined `media_metadata` themselves. The nested `EXISTS` runs against
/// the `media_metadata(media_item_id)` unique index.
pub fn push_metadata_present_item(builder: &mut QueryBuilder<Sqlite>) {
    builder.push(
        " AND (\
           EXISTS (\
             SELECT 1 FROM media_metadata pmm \
             WHERE pmm.media_item_id = mi.id \
               AND NOT (COALESCE(pmm.provider, '') = 'fallback' \
                        AND TRIM(COALESCE(pmm.title, '')) = ''))\
           OR EXISTS (\
             SELECT 1 FROM metadata_overrides pmo \
             WHERE pmo.media_item_id = mi.id \
               AND pmo.field_name = 'title' \
               AND TRIM(pmo.override_value) <> '')\
         )",
    );
}

/// Presentability predicate for a TV-show query: the show itself
/// carries usable metadata, or at least one present episode does (a real
/// provider row, or a title override). A missing episode never hides a show
/// that otherwise has metadata.
///
/// Self-contained — it only needs the show alias `ts`.
pub fn push_metadata_present_show(builder: &mut QueryBuilder<Sqlite>) {
    builder.push(
        " AND (\
           (ts.provider IS NOT NULL \
            AND NOT (COALESCE(ts.provider, '') = 'fallback' \
                     AND TRIM(COALESCE(ts.title, '')) = ''))\
           OR EXISTS (\
             SELECT 1 FROM tv_seasons tvs \
             JOIN media_items emi ON emi.season_id = tvs.id \
             WHERE tvs.show_id = ts.id AND emi.missing_since IS NULL \
               AND (\
                 EXISTS (\
                   SELECT 1 FROM media_metadata emm \
                   WHERE emm.media_item_id = emi.id \
                     AND NOT (COALESCE(emm.provider, '') = 'fallback' \
                              AND TRIM(COALESCE(emm.title, '')) = ''))\
                 OR EXISTS (\
                   SELECT 1 FROM metadata_overrides pmo \
                   WHERE pmo.media_item_id = emi.id \
                     AND pmo.field_name = 'title' \
                     AND TRIM(pmo.override_value) <> '')\
               )\
           )\
         )",
    );
}
