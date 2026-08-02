-- Per-user library access for MAR-033 (multi-user).
-- Admin users can see all libraries; standard users can only see
-- libraries listed here. Default-deny: new non-admin accounts have
-- zero rows and see zero libraries until an admin grants access.

CREATE TABLE IF NOT EXISTS user_libraries (
    user_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    library_id INTEGER NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, library_id)
);

CREATE INDEX idx_user_libraries_user ON user_libraries(user_id);
CREATE INDEX idx_user_libraries_library ON user_libraries(library_id);
