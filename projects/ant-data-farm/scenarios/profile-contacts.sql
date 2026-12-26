-- Users whose profiles show each state of their emails and phone numbers, logged in as by their
-- API tokens: the typesofants_auth cookie set to <username>:<token> is a full login, past
-- two-factor (try_api_token_authentication in ant-on-the-web).
--
--   scenarionew   cookie scenarionew:scenarionewtoken     no contacts, an account from before two-factor
--   scenarioone   cookie scenarioone:scenariononetoken    one verified email, its primary
--   scenariomany  cookie scenariomany:scenariomanytoken   two verified emails and phone numbers, the
--                                                         first number primary, and a pending email
--                                                         and phone number
--
-- Each logs in with the password ant-scenario-password too. The pending contacts' code is
-- ant-scene, and they stay pending, their codes valid for 10 years. Applying it again puts the
-- users back in these states.

begin;

insert into registered_user (user_name, password_hash, role_id)
select
  scenario.user_name,
  '$argon2id$v=19$m=19456,t=2,p=1$nSn+AxUwj3gLJriHo6Tugw$3mm3SopTyUazcyIH+OedJakzfW29xXscv42h4bi000c',
  (select role_id from user_role where role_name = 'user')
from (values ('scenarionew'), ('scenarioone'), ('scenariomany')) as scenario(user_name)
on conflict (user_name) do update set password_hash = excluded.password_hash, updated_at = now()
;

create temporary table scenario_user on commit drop as
select user_id, user_name
from registered_user
where user_name in ('scenarionew', 'scenarioone', 'scenariomany')
;

delete from api_token where user_id in (select user_id from scenario_user);
delete from verification_attempt where user_id in (select user_id from scenario_user);
delete from registered_user_email where user_id in (select user_id from scenario_user);
delete from registered_user_phone_number where user_id in (select user_id from scenario_user);

insert into api_token (user_id, api_token_hash)
select scenario_user.user_id, token.api_token_hash
from scenario_user
join (
  values
    ('scenarionew', '$argon2id$v=19$m=19456,t=2,p=1$QMfy1iDIDHOg4VpS00LUaQ$/N1wjrgAyPo3X0UPHbfsBosRRsxr/unJFtjSmLeX6uQ'),
    ('scenarioone', '$argon2id$v=19$m=19456,t=2,p=1$2m9t552yTxBKo44ux+CR/g$MY9ezSQD5hYrIARNTk6wIJCu3MnQGvUHBM4GYS151wA'),
    ('scenariomany', '$argon2id$v=19$m=19456,t=2,p=1$W8PmHOlW3VbczIq6GXGBzA$/893VZzXLKG7w4BXgPEBKUfYJooASaQ5sm+xX3H06vo')
) as token(user_name, api_token_hash) using (user_name)
;

-- A contact is on the account, and verified, as POST /api/users/verification-attempt leaves it.
create temporary table scenario_contact on commit drop as
select scenario_user.user_id, contact.method, contact.contact
from scenario_user
join (
  values
    ('scenarioone', 'email', 'scenario-one@example.com'),
    ('scenariomany', 'email', 'scenario-many@example.com'),
    ('scenariomany', 'email', 'scenario-many.second@example.com'),
    ('scenariomany', 'phone', '+15555550100'),
    ('scenariomany', 'phone', '+15555550101')
) as contact(user_name, method, contact) using (user_name)
;

insert into registered_user_email (user_id, user_email)
select user_id, contact from scenario_contact where method = 'email';

insert into registered_user_phone_number (user_id, phone_number)
select user_id, contact from scenario_contact where method = 'phone';

insert into verification_attempt
  (user_id, unique_key, verification_method, expiration_seconds, one_time_code, is_verified, verified_at)
select user_id, contact, method, 300, 'scenario', true, now()
from scenario_contact
;

-- The contact two-factor sends its code to unasked. Deleting the contacts above cleared it.
update registered_user u
set
  primary_email = primary_contact.email,
  primary_phone_number = primary_contact.phone_number
from (
  values
    ('scenarioone', 'scenario-one@example.com', null),
    ('scenariomany', null, '+15555550100')
) as primary_contact(user_name, email, phone_number)
where u.user_name = primary_contact.user_name
;

-- A contact sent a code that isn't entered yet, as POST /api/users/email leaves it.
insert into verification_attempt
  (user_id, unique_key, verification_method, expiration_seconds, one_time_code)
select
  scenario_user.user_id,
  pending.contact,
  pending.method,
  10 * 365 * 24 * 60 * 60,
  '$argon2id$v=19$m=19456,t=2,p=1$XAtX7LBSSAZNL2iIgsfAwA$IweuYP8DWBvWEYhChKVT5H6XssjDl8JjGixKfb8IH0E'
from scenario_user
join (
  values
    ('scenariomany', 'email', 'scenario-many.pending@example.com'),
    ('scenariomany', 'phone', '+15555550102')
) as pending(user_name, method, contact) using (user_name)
;

commit;
