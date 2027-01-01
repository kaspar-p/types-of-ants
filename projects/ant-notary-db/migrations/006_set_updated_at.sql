BEGIN;

-- Every table of ours says when each row was made and last changed, as `ah build` checks: a
-- trigger moves updated_at on every update, whatever the query names. SPIRE's tables are SPIRE's.
create or replace function set_updated_at() returns trigger as $$
begin
  new.updated_at = now();
  return new;
end;
$$ language plpgsql;

create trigger set_updated_at before update on migration for each row execute function set_updated_at();

insert into migration (migration_label) values ('set-updated-at');

COMMIT;
