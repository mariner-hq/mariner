-- MAR-024: needs_review flag for auto-resolved ambiguous matches.
-- When enrichment auto-selects the best-ranked result from a provider's
-- search (without human disambiguation), this flag is set so a future UI
-- task can surface "confirm this match" to the user.

ALTER TABLE media_metadata ADD COLUMN needs_review INTEGER NOT NULL DEFAULT 0;
