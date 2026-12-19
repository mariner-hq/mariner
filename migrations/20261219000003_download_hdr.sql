-- Remember whether a prepared download requested HDR/10-bit output and the
-- dynamic range actually delivered, so the API can report it and retries keep
-- the same rendition semantics. Additive, with safe defaults for old rows.
ALTER TABLE downloads ADD COLUMN hdr INTEGER NOT NULL DEFAULT 0;
ALTER TABLE downloads ADD COLUMN delivered_mode TEXT NOT NULL DEFAULT 'sdr';
