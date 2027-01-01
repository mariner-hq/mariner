-- Match both newest-first session lists, including ties within one second.
CREATE INDEX idx_sessions_created_id ON sessions(created_at DESC, id DESC);
CREATE INDEX idx_sessions_user_created_id ON sessions(user_id, created_at DESC, id DESC);
