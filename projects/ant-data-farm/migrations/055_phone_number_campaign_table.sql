BEGIN;

-- Each number that texted us and what we've sent it, a column per campaign. A campaign's column
-- is null until the number gets its text; setting it back to null sends it again. Empty at
-- first: every number is welcomed on its next text.
create table phone_number_campaign (
  phone_number varchar(32) primary key, -- +19994442222, as registered_user_phone_number has it
  welcome_message_received_at timestamp with time zone
);

insert into migration (migration_label) values ('create-phone-number-campaign');

COMMIT;
