BEGIN;

-- ant-notary's own tables are SPIRE's, which spire-server creates and upgrades itself when it
-- starts. Migrations here only set up what's around them.
create or replace function random_string(int) returns varchar(64) as $$
  select substr(md5(random()::varchar(64)), 0, $1+1);
$$ language sql;

create table migration (
  migration_id text primary key default ('m-' || random_string(8)),
  migration_seq serial not null,
  migration_label varchar(255) unique not null,
  created_at timestamp with time zone not null default now(),
  updated_at timestamp with time zone not null default now()
);

insert into migration (migration_label) values ('migration-table');

COMMIT;
