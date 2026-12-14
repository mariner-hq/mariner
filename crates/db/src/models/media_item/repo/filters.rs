use super::*;

/// Push `AND {alias}.library_id IN (…)`; nothing for `None` (admins) and
/// `IN (SELECT 1 WHERE 0)` for an empty grant set (a user with no grants sees
/// nothing). Shared by every cross-library content query.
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

/// Push `?, ?, …` (or `SELECT 1 WHERE 0` for the empty set) — the id-list body
/// shared by the library filters.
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

/// Push a grant filter for a TV-show query: `tv_shows` carries its `library_id`
/// directly, so a show is visible when its own library is granted.
pub fn push_show_library_filter(builder: &mut QueryBuilder<Sqlite>, allowed: Option<&[LibraryId]>) {
    let Some(ids) = allowed else { return };
    builder.push(" AND ts.library_id IN (");
    push_id_list(builder, ids);
    builder.push(")");
}

/// Presentability predicate for a media-item query: the effective title must be
/// usable — a non-empty `media_metadata.title` or a title override. Non-presentable
/// items are hidden from every user-facing listing. Needs only the `mi` alias.
pub fn push_metadata_present_item(builder: &mut QueryBuilder<Sqlite>) {
    builder.push(
        " AND (\
           EXISTS (\
             SELECT 1 FROM media_metadata pmm \
             WHERE pmm.media_item_id = mi.id \
               AND TRIM(COALESCE(pmm.title, '')) <> '')\
           OR EXISTS (\
             SELECT 1 FROM metadata_overrides pmo \
             WHERE pmo.media_item_id = mi.id \
               AND pmo.field_name = 'title' \
               AND TRIM(pmo.override_value) <> '')\
         )",
    );
}

/// Presentability predicate for a TV-show query: the show has a non-empty title
/// after trim, or at least one present episode has a usable effective title. A
/// provider match is not required; a missing episode never hides a show with a
/// usable title. Needs only the `ts` alias.
pub fn push_metadata_present_show(builder: &mut QueryBuilder<Sqlite>) {
    builder.push(
        " AND (\
           TRIM(COALESCE(ts.title, '')) <> ''\
           OR EXISTS (\
             SELECT 1 FROM tv_seasons tvs \
             JOIN media_items emi ON emi.season_id = tvs.id \
             WHERE tvs.show_id = ts.id AND emi.missing_since IS NULL \
               AND (\
                 EXISTS (\
                   SELECT 1 FROM media_metadata emm \
                   WHERE emm.media_item_id = emi.id \
                     AND TRIM(COALESCE(emm.title, '')) <> '')\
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
pub(crate) const UNMATCHED_ITEM: &str = "((mm.provider IS NULL OR mm.provider = 'fallback') AND \
    TRIM(COALESCE(mm.poster_url, '')) = '' AND TRIM(COALESCE(mm.backdrop_url, '')) = '')";
pub(crate) const UNMATCHED_SHOW: &str = "((ts.provider IS NULL OR ts.provider = 'fallback') AND \
    TRIM(COALESCE(ts.poster_url, '')) = '' AND TRIM(COALESCE(ts.backdrop_url, '')) = '')";
