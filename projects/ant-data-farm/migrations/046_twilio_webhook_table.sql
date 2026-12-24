BEGIN;

-- Every webhook Twilio sends, a text someone sent us or what became of one we sent, as Twilio
-- sent it: its form fields as one JSON object. Kept whole until what's needed from them is known.
create table twilio_webhook (
  created_at timestamp with time zone not null default now(),
  payload jsonb not null
);

insert into migration (migration_label)
values
  ('add-twilio-webhook-table')
;

COMMIT;
