-- The catalog is built from manifest_json; the duplicated name/description
-- columns were never read and could drift from the package they describe.
--
-- ROLLBACK: irreversible. SQLite cannot restore the dropped values; restore
-- from the pre-migration backup (ADR-088) if a rollback is ever required.
ALTER TABLE themes DROP COLUMN name;
ALTER TABLE themes DROP COLUMN description;
