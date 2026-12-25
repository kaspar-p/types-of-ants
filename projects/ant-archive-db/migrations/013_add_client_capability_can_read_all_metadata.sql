BEGIN;

-- Lets a client read every bucket's listing and where every object's shards are placed, like
-- ant-archive-fe, without owning them. It reads no object's bytes.
alter table archive_client
add column capability_can_read_all_metadata boolean not null default false;

insert into migration (migration_label) values ('add-client-capability-can-read-all-metadata');

COMMIT;
