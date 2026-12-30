BEGIN;

-- Each text someone sent us suggesting an ant, once per message however often Twilio delivers it,
-- and the ant it became, if it was one. A number's latest text is what its next is throttled by.
create table ant_text (
  message_sid varchar(34) primary key,
  phone_number varchar(32) not null,
  received_at timestamp with time zone not null,
  ant_id uuid references ant (ant_id)
);

create index ant_text_phone_number_received_at on ant_text (phone_number, received_at);

insert into migration (migration_label) values ('create-ant-text');

COMMIT;
