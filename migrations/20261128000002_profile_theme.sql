-- Per-user theme selection: a profile may override the system default with any
-- catalog theme. NULL = use the persona preset / system default.
ALTER TABLE profiles ADD COLUMN theme_id TEXT;
