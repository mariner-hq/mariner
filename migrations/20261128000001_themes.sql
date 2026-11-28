-- Theme packages (MAR-149 / ADR-089): uploaded manifests plus the single
-- server-wide active theme. Built-ins are embedded in the binary, so they are
-- not rows; `active_theme_id` may name a built-in or an uploaded package.

CREATE TABLE themes (
    id            TEXT PRIMARY KEY NOT NULL,
    name          TEXT NOT NULL,
    description   TEXT,
    manifest_json TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);

CREATE TABLE theme_state (
    id              TEXT PRIMARY KEY NOT NULL,
    active_theme_id TEXT NOT NULL,
    updated_at      INTEGER NOT NULL
);

INSERT INTO theme_state (id, active_theme_id, updated_at)
VALUES ('active', 'mariner-dark', 0);
