-- Admin kill switch: when disabled the boot payload ignores the catalog and
-- per-user/persona selections, pinning everyone to the built-in default.
ALTER TABLE theme_state ADD COLUMN enabled INTEGER NOT NULL DEFAULT 1;
