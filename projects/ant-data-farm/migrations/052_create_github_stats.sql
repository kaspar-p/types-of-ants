BEGIN;

-- The table for storing GitHub stats for displaying the card
create table github_stats (
  username text primary key,
  stats jsonb not null,
  fetched_at timestamptz not null default now()
);

insert into migration (migration_label) values ('create-github-stats');

COMMIT;
