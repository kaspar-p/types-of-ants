BEGIN;

-- Every table of ours says when each row was made and last changed, as `ah build` checks: created_at
-- and updated_at, and a trigger that moves updated_at on every update, whatever the query names.
-- The mirrors take their columns from the databases they mirror.
create or replace function set_updated_at() returns trigger as $$
begin
  new.updated_at = now();
  return new;
end;
$$ language plpgsql;

alter table migration add column updated_at timestamp with time zone not null default now();
update migration set updated_at = created_at;

create trigger set_updated_at before update on migration for each row execute function set_updated_at();

insert into migration (migration_label) values ('created-at-updated-at-everywhere');

COMMIT;
