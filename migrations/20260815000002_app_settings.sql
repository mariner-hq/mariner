-- Runtime-editable settings: DB overrides on top of the file/env config.
-- One row per setting; the key IS the primary key (a settings row is its key —
-- ADR-030 §8 allows key-as-PK for token/composite tables). Values are
-- JSON-encoded so every setting kind round-trips through serde_json::Value.
CREATE TABLE app_settings (
  key        TEXT PRIMARY KEY,          -- dotted key path, e.g. 'auth.session_expiry_hours'
  value      TEXT NOT NULL,             -- JSON-encoded value (serde_json::Value)
  updated_at INTEGER NOT NULL           -- unix seconds
);
