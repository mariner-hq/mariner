CREATE TABLE profiles (
    id                  TEXT PRIMARY KEY NOT NULL,
    user_id             TEXT NOT NULL UNIQUE REFERENCES users(id) ON DELETE CASCADE,
    display_name        TEXT NOT NULL,
    kind                TEXT NOT NULL DEFAULT 'standard'
                            CHECK(kind IN ('standard', 'kid', 'grandparent')),
    avatar_key          TEXT,
    max_content_rating  TEXT,
    created_at          INTEGER NOT NULL,
    updated_at          INTEGER NOT NULL
);

CREATE TABLE profile_preferences (
    profile_id  TEXT NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
    key         TEXT NOT NULL,
    value       TEXT NOT NULL,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (profile_id, key)
);

-- The content ceiling is a property of the viewer profile, not of the credential.
ALTER TABLE users DROP COLUMN max_content_rating;
