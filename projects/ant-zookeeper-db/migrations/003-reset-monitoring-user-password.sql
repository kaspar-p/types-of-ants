BEGIN;

-- Once set the monitoring login's password from a secret, as a shell migration. Nothing logs in
-- with a password now (projects/ant-base-db/pg_hba.conf), and a later migration drops the login,
-- so this only records itself, and every database ends the same as the ones it ran on.
insert into migration (migration_label) values ('reset-monitoring-user-pw');

COMMIT;
