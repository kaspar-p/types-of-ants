-- ant-data-silo's own database, the one ant-db-hand's /query reads. Its schemas are each source
-- database's mirror and changelog, made by ant-zookeeper's analytics_sync_schema step, see
-- docs/design/2026-12-24-data-silo.md.
BEGIN;

create table migration (
  migration_seq serial primary key,
  migration_label text unique not null,
  created_at timestamp with time zone not null default now()
);

-- Whoever asks /query, as the hand connects for them: it may read what the sync step grants it and
-- nothing else. The hand gives it a new password each time it logs in as it. Its name is
-- ant-zookeeper's QUERY_ROLE and the hand's QUERY_ROLE variable in the Compose file.
create role ant_data_silo_query login;
alter role ant_data_silo_query set default_transaction_read_only = on;

-- Nothing of its own: no temporary tables, and nothing made in public.
do $$
begin
  execute format('revoke temporary on database %I from public', current_database());
end
$$;
revoke create on schema public from public;

insert into migration (migration_label) values ('bootstrap');

COMMIT;
