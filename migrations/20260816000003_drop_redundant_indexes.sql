-- Index-discipline cleanup — the 2026-07-30 pass removed redundant explicit
-- indexes but missed these two. Each duplicates the leftmost column of a
-- UNIQUE/PK constraint, whose implicit index already covers the lookup:
--   tv_seasons(show_id)     — covered by UNIQUE(show_id, season_number)
--   user_libraries(user_id) — covered by PRIMARY KEY (user_id, library_id)
-- idx_user_libraries_library stays: library_id is not a leftmost PK column.
DROP INDEX idx_tv_seasons_show_id;
DROP INDEX idx_user_libraries_user;
