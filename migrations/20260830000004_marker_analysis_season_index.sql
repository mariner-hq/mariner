-- MAR-045 — index the per-season analysis lookup.
-- `marker_analysis` is keyed (show_id, season_id) but is queried BY season_id
-- alone (`find_by_season` on every D-10 freshness check and the failed-row
-- status query) — the PK's leftmost column can't serve that. One small index;
-- rows are per (show, season), so the cost is negligible.
CREATE INDEX IF NOT EXISTS idx_marker_analysis_season_id ON marker_analysis(season_id);
