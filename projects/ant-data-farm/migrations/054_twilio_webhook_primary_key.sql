BEGIN;

-- ant-data-silo names each row by its table's primary key, and refuses a table without one.
alter table twilio_webhook
  add column twilio_webhook_id uuid primary key default gen_random_uuid();

insert into migration (migration_label) values ('twilio-webhook-primary-key');

COMMIT;
