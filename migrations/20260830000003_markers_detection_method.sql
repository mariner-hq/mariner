-- MAR-045 addendum (D-17) — detection-method provenance for detection rows.
-- Diagnostic only: exists so the corpus pass can measure recall per method
-- (audio consensus vs structural black-frame). Never read by the player, the
-- API DTO, or D-2 precedence — NULL for embedded/manual rows.
-- 'fused' added in place (2026-09-01, D-11 amendment): audio + structural
-- both fired for an episode and were combined (union when contiguous, else
-- the longer interval). WIP premise — no deployed data, edit in place.

ALTER TABLE media_markers ADD COLUMN detection_method TEXT
    CHECK (detection_method IS NULL OR detection_method IN ('audio', 'structural', 'fused'));
