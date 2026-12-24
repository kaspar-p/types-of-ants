BEGIN;

-- The newsletter's addresses, apart from accounts. They were emails of the 'nobody' user, or emails
-- on an account nobody proved they read, which took the address from anyone adding it later.
create table newsletter_subscription (
  email varchar(255) primary key, -- The address the newsletter goes to.
  subscribed_at timestamp with time zone not null default now()
);

-- An email is verified once a code sent to it for that user was entered, as is_email_verified reads.
create temporary table unverified_email on commit drop as
select e.user_id, e.user_email
from registered_user_email e
where not exists (
  select 1 from verification_attempt v
  where
    v.user_id = e.user_id and
    v.verification_method = 'email' and
    v.unique_key = e.user_email and
    v.is_verified = true
);

-- Every address 'nobody' holds was a newsletter signup, but the one migration 001 gave it.
insert into newsletter_subscription (email)
select e.user_email
from registered_user_email e
join registered_user u on u.user_id = e.user_id
where u.user_name = 'nobody' and e.user_email <> 'nobody@typesofants.org'
union
select unverified_email.user_email
from unverified_email
join registered_user u on u.user_id = unverified_email.user_id
where u.user_name <> 'nobody'
;

delete from registered_user_email e
using registered_user u
where
  u.user_id = e.user_id and (
    u.user_name = 'nobody' or
    exists (
      select 1 from unverified_email
      where unverified_email.user_id = e.user_id and unverified_email.user_email = e.user_email
    )
  )
;

-- 'nobody' is the author of anonymous suggestions and holds no contacts: its phone number was
-- migration 022's placeholder.
delete from registered_user_phone_number p
using registered_user u
where u.user_id = p.user_id and u.user_name = 'nobody'
;

-- Removing a contact deletes its row. Nothing ever set or read this.
alter table registered_user_phone_number drop column deleted_at;

insert into migration (migration_label)
values
  ('add-newsletter-subscription-table')
;

COMMIT;
