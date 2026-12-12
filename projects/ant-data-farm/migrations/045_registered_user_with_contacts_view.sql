BEGIN;

-- A user as the services read one: their role, emails and phone numbers in one row. A lookup is
-- one query against it, instead of one for the user and one each for their emails and numbers.
create view registered_user_with_contacts as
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
  ) as phone_numbers
from
  registered_user
  join user_role on registered_user.role_id = user_role.role_id
;

insert into migration (migration_label)
values
  ('add-registered-user-with-contacts-view')
;

COMMIT;
