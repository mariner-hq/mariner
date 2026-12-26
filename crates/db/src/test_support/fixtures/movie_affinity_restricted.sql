-- Apply after movie_affinity.sql. Only the seed and one distinct match
-- per lane survive; all unavailable rows precede the matches in each index.
INSERT INTO libraries(id,name,type,created_at,updated_at)
VALUES ('00000000-0000-4000-8000-000000000001','Private','movie',1,1);
UPDATE media_items SET library_id = '00000000-0000-4000-8000-000000000001'
WHERE CAST(substr(path,2) AS INTEGER) > 5000;
UPDATE media_items SET missing_since = 1 WHERE path = '/5';
DELETE FROM media_item_genres WHERE media_item_id IN (
    SELECT id FROM media_items WHERE path IN ('/2','/3')
);
UPDATE media_metadata SET
    year = CASE WHEN title IN ('/1','/2') THEN 2020 ELSE 1980 END,
    franchise_id = CASE WHEN title NOT IN ('/3','/4') THEN '10' END,
    content_rating = CASE WHEN CAST(substr(title,2) AS INTEGER) BETWEEN 7 AND 5000 THEN 'R' ELSE 'PG' END;
UPDATE media_metadata SET title = '' WHERE title = '/6';
UPDATE media_item_cast SET billing_order = 1;
INSERT INTO media_item_cast(id,media_item_id,person_id,billing_order,created_at)
SELECT id,id,'lead',0,1 FROM media_items WHERE CAST(substr(path,2) AS INTEGER) >= 5;
