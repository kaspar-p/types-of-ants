BEGIN;

-- Every role finds the tables in the typesofants schema, as 001 sets for the database. 001 gained
-- its alter database on 2025-07-20 (dd094508), after prod's database had already run it, so prod's
-- never had the setting, and found the tables only through "$user" while its owner, the one login,
-- was named typesofants. Each service
-- now logs in as its own role, named after its certificate (projects/ant-base-db/pg_hba.conf).
alter database typesofants set search_path to typesofants;

insert into migration (migration_label)
values
  ('search-path-for-every-role')
;

COMMIT;
