BEGIN;

-- The one contact two-factor sends its code to without asking where: an email or a phone number
-- on the account, never both. Removing the contact leaves the user without a primary, and only
-- that column is cleared, not the user_id the foreign key shares.
alter table registered_user
  add column primary_email varchar(255),
  add column primary_phone_number varchar(32),
  add constraint fk_primary_email foreign key (user_id, primary_email)
    references registered_user_email (user_id, user_email)
    on delete set null (primary_email),
  add constraint fk_primary_phone_number foreign key (user_id, primary_phone_number)
    references registered_user_phone_number (user_id, phone_number)
    on delete set null (primary_phone_number),
  add constraint one_primary_contact check (primary_email is null or primary_phone_number is null)
;

-- Each user's first verified contact still on their account, as a contact verified later becomes
-- primary only when the user has none.
with first_verified as (
  select distinct on (v.user_id) v.user_id, v.verification_method, v.unique_key
  from verification_attempt v
  where
    v.is_verified and (
      (v.verification_method = 'email' and exists (
        select 1 from registered_user_email e
        where e.user_id = v.user_id and e.user_email = v.unique_key
      )) or
      (v.verification_method = 'phone' and exists (
        select 1 from registered_user_phone_number p
        where p.user_id = v.user_id and p.phone_number = v.unique_key
      ))
    )
  order by v.user_id, v.verified_at nulls last
)
update registered_user u
set
  primary_email = case when f.verification_method = 'email' then f.unique_key end,
  primary_phone_number = case when f.verification_method = 'phone' then f.unique_key end
from first_verified f
where f.user_id = u.user_id
;

-- Views keep the columns they were made with: the new ones join at the end.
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
  registered_user.primary_phone_number
from
  registered_user
  join user_role on registered_user.role_id = user_role.role_id
;

insert into migration (migration_label)
values
  ('add-primary-contact')
;

COMMIT;
