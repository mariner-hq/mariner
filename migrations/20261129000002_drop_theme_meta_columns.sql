-- The catalog is built from manifest_json; the duplicated name/description
-- columns were never read and could drift from the package they describe.
ALTER TABLE themes DROP COLUMN name;
ALTER TABLE themes DROP COLUMN description;
