-- Disposable in-memory catalog for the browse query plan test.
INSERT INTO libraries(id,name,type,created_at,updated_at)
VALUES ('00000000-0000-4000-8000-000000000000','Movies','movie',1,1);
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i < 10000)
INSERT INTO media_items(id,library_id,path,size,mtime,created_at,updated_at)
SELECT printf('00000000-0000-4000-8000-%012d', i),'00000000-0000-4000-8000-000000000000','/'||i,1,1,1,1 FROM n;
INSERT INTO media_metadata(id,media_item_id,title,provider,provider_id,franchise_id,created_at,updated_at)
SELECT id,id,path,'tmdb',id,CASE WHEN path IN ('/1','/2') THEN '10' END,1,1 FROM media_items;
INSERT INTO genres VALUES ('action','action','Action',1,1);
INSERT INTO media_item_genres SELECT id,id,'action',1 FROM media_items;
INSERT INTO people(id,name,created_at,updated_at) VALUES ('lead','Lead',1,1);
INSERT INTO media_item_cast(id,media_item_id,person_id,billing_order,created_at)
SELECT id,id,'lead',0,1 FROM media_items WHERE path IN ('/1','/3');
