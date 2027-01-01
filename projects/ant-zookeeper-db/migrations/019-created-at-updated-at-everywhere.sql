BEGIN;

-- Every table says when each row was made and last changed, as `ah build` checks: created_at and
-- updated_at, and a trigger that moves updated_at on every update, whatever the query names.
create or replace function set_updated_at() returns trigger as $$
begin
  new.updated_at = now();
  return new;
end;
$$ language plpgsql;

alter table architecture
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
alter table host
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();

-- Edges and events are never changed, so a row made before this migration last changed when it
-- was made.
alter table pipeline_engine_edge
  add column updated_at timestamp with time zone not null default now();
update pipeline_engine_edge set updated_at = created_at;
alter table pipeline_engine_node_event
  add column updated_at timestamp with time zone not null default now();
update pipeline_engine_node_event set updated_at = created_at;
alter table pipeline_engine_pipeline_event
  add column updated_at timestamp with time zone not null default now();
update pipeline_engine_pipeline_event set updated_at = created_at;

-- After the backfills, so they keep the times they set.
create trigger set_updated_at before update on architecture for each row execute function set_updated_at();
create trigger set_updated_at before update on artifact for each row execute function set_updated_at();
create trigger set_updated_at before update on host for each row execute function set_updated_at();
create trigger set_updated_at before update on migration for each row execute function set_updated_at();
create trigger set_updated_at before update on pipeline_engine_edge for each row execute function set_updated_at();
create trigger set_updated_at before update on pipeline_engine_job for each row execute function set_updated_at();
create trigger set_updated_at before update on pipeline_engine_node for each row execute function set_updated_at();
create trigger set_updated_at before update on pipeline_engine_node_event for each row execute function set_updated_at();
create trigger set_updated_at before update on pipeline_engine_pipeline for each row execute function set_updated_at();
create trigger set_updated_at before update on pipeline_engine_pipeline_event for each row execute function set_updated_at();
create trigger set_updated_at before update on project for each row execute function set_updated_at();
create trigger set_updated_at before update on project_instance for each row execute function set_updated_at();
create trigger set_updated_at before update on project_secret for each row execute function set_updated_at();
create trigger set_updated_at before update on revision for each row execute function set_updated_at();
create trigger set_updated_at before update on secret for each row execute function set_updated_at();

insert into migration (migration_label) values ('created-at-updated-at-everywhere');

COMMIT;
