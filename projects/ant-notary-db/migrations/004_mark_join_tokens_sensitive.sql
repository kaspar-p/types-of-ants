BEGIN;

-- A column whose comment starts with 'sensitive' is never streamed to ant-data-silo, where anyone
-- with `ah tool db query` reads it. A join token, used first, is the host it names. SPIRE creates
-- join_tokens at ant-notary's first start, after this migration, so the comment is written when
-- the table is, in the same transaction, before any token exists.
create or replace function ant_notary_mark_sensitive() returns event_trigger as $$
declare
  command record;
begin
  for command in select * from pg_event_trigger_ddl_commands() loop
    if command.command_tag = 'CREATE TABLE' and command.object_identity = 'public.join_tokens' then
      comment on column public.join_tokens.token is 'sensitive: a single-use join token, which is the host it names until used';
    end if;
  end loop;
end;
$$ language plpgsql;

-- Event triggers fire in alphabetical order: this one sorts before ant-data-silo's
-- ant_data_silo_republish, which then leaves the column out of the publication.
create event trigger ant_a_notary_sensitive on ddl_command_end
  when tag in ('CREATE TABLE')
  execute function ant_notary_mark_sensitive();

insert into migration (migration_label) values ('mark-join-tokens-sensitive');

COMMIT;
