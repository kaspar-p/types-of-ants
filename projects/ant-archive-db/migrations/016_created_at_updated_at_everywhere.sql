BEGIN;

-- Every table says when each row was made and last changed, as `ah build` checks: created_at and
-- updated_at, and a trigger that moves updated_at on every update, whatever the query names.
create or replace function set_updated_at() returns trigger as $$
begin
  new.updated_at = now();
  return new;
end;
$$ language plpgsql;

-- A row made before this migration last changed at the latest time it already kept.
alter table archive_bucket add column updated_at timestamp with time zone not null default now();
update archive_bucket set updated_at = created_at;

alter table archive_client add column updated_at timestamp with time zone not null default now();
update archive_client set updated_at = created_at;

alter table archive_kek_version
  add column updated_at timestamp with time zone not null default now();
update archive_kek_version set updated_at = greatest(created_at, retired_at);

alter table archive_reservation
  add column updated_at timestamp with time zone not null default now();
update archive_reservation set updated_at = created_at;

alter table archive_storage_node
  add column updated_at timestamp with time zone not null default now();
update archive_storage_node set updated_at = greatest(created_at, deactivated_at);

-- After the backfills, so they keep the times they set.
create trigger set_updated_at before update on archive_bucket for each row execute function set_updated_at();
create trigger set_updated_at before update on archive_chunk for each row execute function set_updated_at();
create trigger set_updated_at before update on archive_client for each row execute function set_updated_at();
create trigger set_updated_at before update on archive_job for each row execute function set_updated_at();
create trigger set_updated_at before update on archive_kek_version for each row execute function set_updated_at();
create trigger set_updated_at before update on archive_key for each row execute function set_updated_at();
create trigger set_updated_at before update on archive_object for each row execute function set_updated_at();
create trigger set_updated_at before update on archive_placement for each row execute function set_updated_at();
create trigger set_updated_at before update on archive_reservation for each row execute function set_updated_at();
create trigger set_updated_at before update on archive_shard for each row execute function set_updated_at();
create trigger set_updated_at before update on archive_storage_node for each row execute function set_updated_at();
create trigger set_updated_at before update on migration for each row execute function set_updated_at();

insert into migration (migration_label) values ('created-at-updated-at-everywhere');

COMMIT;
