-- OIDC identity linking (MAR-037 follow-up).
-- Each user can optionally be linked to an external OIDC provider.
-- The (issuer, subject) pair is the canonical identity key per the OIDC spec.
-- A partial unique index ensures at most one Mariner account per OIDC identity,
-- while still allowing multiple NULL rows (users without OIDC linkage).

ALTER TABLE users ADD COLUMN oidc_subject TEXT;
ALTER TABLE users ADD COLUMN oidc_issuer  TEXT;

CREATE UNIQUE INDEX idx_users_oidc_identity
    ON users(oidc_issuer, oidc_subject)
    WHERE oidc_subject IS NOT NULL;
