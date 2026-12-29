-- Five shared leads, eight overlapping genres, a known original country
-- and just three eligible non-source movies. Keep each in a distinct lane.
UPDATE media_metadata SET original_country = 'EG', original_language = 'ar';
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 7)
INSERT INTO genres SELECT 'g'||i,'key'||i,'genre'||i,1,1 FROM n;
INSERT INTO media_item_genres
SELECT m.id||g.id,m.id,g.id,1 FROM media_items m CROSS JOIN genres g
WHERE g.id <> 'action' AND m.path NOT IN ('/2','/3');
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 4)
INSERT INTO people(id,name,created_at,updated_at) SELECT 'p'||i,'Actor '||i,1,1 FROM n;
INSERT INTO media_item_cast(id,media_item_id,person_id,billing_order,created_at)
SELECT m.id||p.id,m.id,p.id,CAST(substr(p.id,2) AS INTEGER),1
FROM media_items m CROSS JOIN people p WHERE p.id <> 'lead' AND m.path NOT IN ('/2','/4');
