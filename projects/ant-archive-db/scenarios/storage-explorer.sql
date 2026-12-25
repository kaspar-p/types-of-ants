-- Storage nodes, objects and where their chunks are, for ant-archive-fe to show: as the dev
-- client, whose bearer token is dev-bearer-token, which can read all metadata. The file is
-- ant-archive-fe's dev secret ant_archive_fe_token.
--
--   local-node1      sn-dev         64 GB   about 40% used, the node `ah dev` runs
--   scenario-node2   sn-scenario-2  31 GB   over 80% used
--   scenario-node3   sn-scenario-3  26 GB   over 95% used
--   scenario-node4   sn-scenario-4  16 GB   inactive, deactivated 3 days ago
--
-- In b-dev: 2 backups of 3 chunks, a disk image of 6000 chunks (each node's bytes), photos where
-- photos/2026/ant-002.jpg was overwritten 30 minutes ago (obj-scenario-photo-2-old), 120 notes,
-- more than a page, and obj-scenario-failed, an upload that failed after its first chunk, which no
-- key points to. In b-public: site/index.html.
--
-- Only rows: no blob is on any node, and the scenario nodes aren't running. Each chunk is
-- replicated to 3 nodes, as ant-archive's replication places them. Applying it again puts every
-- row back.

begin;

-- What a previous apply left, children first. Keys and objects point at each other.
update archive_key set current_object_id = null where key_id like 'key-scenario-%';
delete from archive_placement p
using archive_shard s, archive_chunk c
where p.shard_id = s.shard_id and s.chunk_id = c.chunk_id and c.object_id like 'obj-scenario-%';
delete from archive_shard s
using archive_chunk c
where s.chunk_id = c.chunk_id and c.object_id like 'obj-scenario-%';
delete from archive_chunk where object_id like 'obj-scenario-%';
delete from archive_object where object_id like 'obj-scenario-%';
delete from archive_key where key_id like 'key-scenario-%';

insert into archive_kek_version (kek_id, is_active, alias)
values ('kek-dev', true, 'dev')
on conflict (kek_id) do update set is_active = true, alias = excluded.alias;

-- The token hash is ant_library::crypto::make_token_hash's, base64 of its sha256.
insert into archive_client (client_id, client_name, token_hash, capability_can_read_all_metadata)
values ('client-dev', 'dev', encode(sha256('dev-bearer-token'::bytea), 'base64'), true)
on conflict (client_id) do update set
  token_hash = excluded.token_hash,
  capability_can_read_all_metadata = true;

insert into archive_bucket (bucket_id, client_id, is_default, read_policy)
values
  ('b-dev', 'client-dev', true, 'private'),
  ('b-public', 'client-dev', false, 'public')
on conflict (bucket_id) do nothing;

insert into archive_storage_node
  (storage_node_id, host_id, is_active, capacity_bytes, protocol, created_at, deactivated_at)
values
  ('sn-dev', 'local-node1', true, 64000000000, 'http', now() - interval '30 days', null),
  ('sn-scenario-2', 'scenario-node2', true, 31000000000, 'http', now() - interval '30 days', null),
  ('sn-scenario-3', 'scenario-node3', true, 26000000000, 'http', now() - interval '20 days', null),
  ('sn-scenario-4', 'scenario-node4', false, 16000000000, 'http', now() - interval '60 days', now() - interval '3 days')
on conflict (storage_node_id) do update set
  host_id = excluded.host_id,
  is_active = excluded.is_active,
  capacity_bytes = excluded.capacity_bytes,
  protocol = excluded.protocol,
  created_at = excluded.created_at,
  deactivated_at = excluded.deactivated_at;

-- Each object: its key, its chunks (4 MiB but the last), the nodes its 3 replicas go to, and
-- whether its key points to it.
create temporary table scenario_object (
  object_id text,
  key_id text,
  bucket_id text,
  key text,
  chunks int,
  last_chunk_bytes int,
  nodes text[],
  created_at timestamp with time zone,
  deleted_at timestamp with time zone,
  is_current bool
) on commit drop;

insert into scenario_object values
  ('obj-scenario-backup-1', 'key-scenario-backup-1', 'b-dev',
   'ant-backing-it-up/backups/ant-data-farm/pgdumpbackup.2026-12-24-00-00.bak.sql.zst',
   3, 1258291, array['sn-dev', 'sn-scenario-2', 'sn-scenario-3'], now() - interval '26 hours', null, true),
  ('obj-scenario-backup-2', 'key-scenario-backup-2', 'b-dev',
   'ant-backing-it-up/backups/ant-data-farm/pgdumpbackup.2026-12-25-00-00.bak.sql.zst',
   3, 1302114, array['sn-scenario-2', 'sn-scenario-3', 'sn-dev'], now() - interval '2 hours', null, true),
  ('obj-scenario-disk', 'key-scenario-disk', 'b-dev', 'images/antworker-disk.img',
   6000, 4194304, array['sn-dev', 'sn-scenario-2', 'sn-scenario-3'], now() - interval '3 days', null, true),
  ('obj-scenario-photo-1', 'key-scenario-photo-1', 'b-dev', 'photos/2026/ant-001.jpg',
   1, 845123, array['sn-scenario-3', 'sn-dev', 'sn-scenario-2'], now() - interval '6 days', null, true),
  ('obj-scenario-photo-2-old', 'key-scenario-photo-2', 'b-dev', 'photos/2026/ant-002.jpg',
   1, 512000, array['sn-dev', 'sn-scenario-3', 'sn-scenario-2'], now() - interval '5 days', now() - interval '30 minutes', false),
  ('obj-scenario-photo-2', 'key-scenario-photo-2', 'b-dev', 'photos/2026/ant-002.jpg',
   1, 498112, array['sn-scenario-2', 'sn-dev', 'sn-scenario-3'], now() - interval '30 minutes', null, true),
  ('obj-scenario-failed', 'key-scenario-failed', 'b-dev', 'uploads/failed.bin',
   3, 2097152, array['sn-dev', 'sn-scenario-2', 'sn-scenario-3'], now() - interval '4 hours', null, false),
  ('obj-scenario-site', 'key-scenario-site', 'b-public', 'site/index.html',
   1, 4213, array['sn-scenario-3', 'sn-scenario-2', 'sn-dev'], now() - interval '12 days', null, true);

insert into scenario_object
select
  'obj-scenario-note-' || i,
  'key-scenario-note-' || i,
  'b-dev',
  'notes/note-' || lpad(i::text, 3, '0') || '.txt',
  1,
  100 + i,
  case i % 3
    when 0 then array['sn-dev', 'sn-scenario-2', 'sn-scenario-3']
    when 1 then array['sn-scenario-2', 'sn-scenario-3', 'sn-dev']
    else array['sn-scenario-3', 'sn-dev', 'sn-scenario-2']
  end,
  now() - make_interval(mins => i),
  null,
  true
from generate_series(1, 120) as i;

insert into archive_key (key_id, bucket_id, key, created_at, updated_at)
select distinct on (key_id) key_id, bucket_id, key, created_at, created_at
from scenario_object
order by key_id, created_at;

insert into archive_object (
  object_id, bucket_id, kek_id, key_id, key, encrypted_dek, dek_nonce, nonce_prefix,
  chunk_strategy, redundancy_strategy, created_at, updated_at, deleted_at
)
select
  object_id, bucket_id, 'kek-dev', key_id, key, '\x00'::bytea, '\x00'::bytea, '\x00'::bytea,
  'fixed_size', 'replication', created_at, created_at, deleted_at
from scenario_object;

-- The failed upload completed only its first chunk.
insert into archive_chunk (object_id, chunk_index, is_complete, chunk_size_bytes, created_at, updated_at)
select
  o.object_id,
  i,
  not (o.object_id = 'obj-scenario-failed' and i > 0),
  case when i = o.chunks - 1 then o.last_chunk_bytes else 4194304 end,
  o.created_at,
  o.created_at
from scenario_object o, generate_series(0, o.chunks - 1) as i;

insert into archive_shard (chunk_id, shard_size_bytes, shard_index, shard_checksum, created_at, updated_at)
select c.chunk_id, c.chunk_size_bytes, s, sha256((c.chunk_id || ':' || s)::bytea), c.created_at, c.created_at
from archive_chunk c, generate_series(0, 2) as s
where c.object_id like 'obj-scenario-%';

-- Storage keys as put_object names them, `{object_id}-{chunk_index:08}-{shard_index}`. The
-- failed upload's later chunks have only their first replica.
insert into archive_placement (shard_id, storage_node_id, storage_key, created_at, updated_at)
select
  s.shard_id,
  o.nodes[s.shard_index + 1],
  o.object_id || '-' || lpad(c.chunk_index::text, 8, '0') || '-' || s.shard_index,
  c.created_at,
  c.created_at
from archive_shard s
  join archive_chunk c on c.chunk_id = s.chunk_id
  join scenario_object o on o.object_id = c.object_id
where c.is_complete or s.shard_index = 0;

update archive_key k
set current_object_id = o.object_id
from scenario_object o
where o.key_id = k.key_id and o.is_current;

commit;
