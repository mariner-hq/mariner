CREATE TABLE installation_state (
    id TEXT PRIMARY KEY NOT NULL CHECK (id = 'server'),
    setup_completed_at INTEGER
);
INSERT INTO installation_state (id) VALUES ('server');
