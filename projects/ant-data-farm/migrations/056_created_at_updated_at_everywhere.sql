BEGIN;

-- Every table says when each row was made and last changed, as `ah build` checks: created_at and
-- updated_at, and a trigger that moves updated_at on every update, whatever the query names.
create or replace function set_updated_at() returns trigger as $$
begin
  new.updated_at = now();
  return new;
end;
$$ language plpgsql;

-- A row made before this migration takes the time it already kept, where it kept one. Otherwise
-- it takes now, the earliest time known to be after it was made.
alter table ant add column updated_at timestamp with time zone not null default now();
update ant set updated_at = created_at;

-- These old columns meant created_at. Code reads and writes created_at from here, the old ones
-- keep their defaults until a later migration drops them, so the code still running before the
-- next deploy goes on working.
alter table registered_user add column created_at timestamp with time zone not null default now();
update registered_user set created_at = user_joined;

alter table favorite
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
update favorite set created_at = favorited_at, updated_at = favorited_at;

alter table ant_declined
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
update ant_declined set created_at = ant_declined_at, updated_at = ant_declined_at;

alter table ant_tweeted
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
update ant_tweeted set created_at = tweeted_at, updated_at = tweeted_at;

alter table newsletter_subscription
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
update newsletter_subscription set created_at = subscribed_at, updated_at = subscribed_at;

alter table ant_text
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
update ant_text set created_at = received_at, updated_at = received_at;

-- A user's stats are rewritten on each fetch, so the last fetch is when the row last changed.
alter table github_stats
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
update github_stats set created_at = fetched_at, updated_at = fetched_at;

alter table phone_number_campaign
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
update phone_number_campaign
  set created_at = welcome_message_received_at, updated_at = welcome_message_received_at
  where welcome_message_received_at is not null;

alter table twilio_webhook add column updated_at timestamp with time zone not null default now();
update twilio_webhook set updated_at = created_at;

alter table verification_attempt
  add column updated_at timestamp with time zone not null default now();
update verification_attempt
  set updated_at = greatest(created_at, verified_at, cancelled_at);

alter table ant_release
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
update ant_release set created_at = release.created_at, updated_at = release.created_at
  from release where release.release_number = ant_release.release_number;

alter table scheduled_tweet_ant
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
update scheduled_tweet_ant
  set created_at = scheduled_tweet.created_at, updated_at = scheduled_tweet.created_at
  from scheduled_tweet where scheduled_tweet.scheduled_tweet_id = scheduled_tweet_ant.scheduled_tweet_id;

alter table registered_user_email
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
update registered_user_email set created_at = registered_user.user_joined,
    updated_at = registered_user.user_joined
  from registered_user where registered_user.user_id = registered_user_email.user_id;

alter table deployment
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
update deployment
  set created_at = deployment_start_time,
      updated_at = coalesce(deployment_end_time, deployment_start_time)
  where deployment_start_time is not null;

alter table test_instance
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
update test_instance
  set created_at = test_instance_start_time at time zone 'UTC',
      updated_at = coalesce(test_instance_end_time, test_instance_start_time) at time zone 'UTC'
  where test_instance_start_time is not null;

alter table architecture
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
alter table deployment_sequence
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
alter table deployment_step
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
alter table host
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
alter table project
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
alter table project_instance
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
alter table test
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();
alter table user_role
  add column created_at timestamp with time zone not null default now(),
  add column updated_at timestamp with time zone not null default now();

-- Views keep the columns they were made with: the new one joins at the end.
create or replace view registered_user_with_contacts as
select
  registered_user.user_id,
  registered_user.user_name,
  registered_user.user_joined,
  registered_user.password_hash,
  user_role.role_name,
  array(
    select user_email from registered_user_email
    where registered_user_email.user_id = registered_user.user_id
  ) as emails,
  array(
    select phone_number from registered_user_phone_number
    where registered_user_phone_number.user_id = registered_user.user_id
  ) as phone_numbers,
  registered_user.primary_email,
  registered_user.primary_phone_number,
  registered_user.created_at
from
  registered_user
  join user_role on registered_user.role_id = user_role.role_id
;

-- After the backfills, so they keep the times they set.
create trigger set_updated_at before update on ant for each row execute function set_updated_at();
create trigger set_updated_at before update on ant_comment for each row execute function set_updated_at();
create trigger set_updated_at before update on ant_declined for each row execute function set_updated_at();
create trigger set_updated_at before update on ant_release for each row execute function set_updated_at();
create trigger set_updated_at before update on ant_text for each row execute function set_updated_at();
create trigger set_updated_at before update on ant_tweeted for each row execute function set_updated_at();
create trigger set_updated_at before update on api_token for each row execute function set_updated_at();
create trigger set_updated_at before update on architecture for each row execute function set_updated_at();
create trigger set_updated_at before update on deployment for each row execute function set_updated_at();
create trigger set_updated_at before update on deployment_sequence for each row execute function set_updated_at();
create trigger set_updated_at before update on deployment_step for each row execute function set_updated_at();
create trigger set_updated_at before update on favorite for each row execute function set_updated_at();
create trigger set_updated_at before update on github_stats for each row execute function set_updated_at();
create trigger set_updated_at before update on host for each row execute function set_updated_at();
create trigger set_updated_at before update on migration for each row execute function set_updated_at();
create trigger set_updated_at before update on newsletter_subscription for each row execute function set_updated_at();
create trigger set_updated_at before update on phone_number_campaign for each row execute function set_updated_at();
create trigger set_updated_at before update on project for each row execute function set_updated_at();
create trigger set_updated_at before update on project_instance for each row execute function set_updated_at();
create trigger set_updated_at before update on registered_user for each row execute function set_updated_at();
create trigger set_updated_at before update on registered_user_email for each row execute function set_updated_at();
create trigger set_updated_at before update on registered_user_github for each row execute function set_updated_at();
create trigger set_updated_at before update on registered_user_phone_number for each row execute function set_updated_at();
create trigger set_updated_at before update on release for each row execute function set_updated_at();
create trigger set_updated_at before update on scheduled_tweet for each row execute function set_updated_at();
create trigger set_updated_at before update on scheduled_tweet_ant for each row execute function set_updated_at();
create trigger set_updated_at before update on test for each row execute function set_updated_at();
create trigger set_updated_at before update on test_instance for each row execute function set_updated_at();
create trigger set_updated_at before update on twilio_webhook for each row execute function set_updated_at();
create trigger set_updated_at before update on user_role for each row execute function set_updated_at();
create trigger set_updated_at before update on verification_attempt for each row execute function set_updated_at();
create trigger set_updated_at before update on web_action for each row execute function set_updated_at();

insert into migration (migration_label) values ('created-at-updated-at-everywhere');

COMMIT;
