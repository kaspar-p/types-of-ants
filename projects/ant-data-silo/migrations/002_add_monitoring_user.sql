BEGIN;

-- ant-measuring-the-database's login, whose password 003 sets. pg_monitor reads every statistics
-- view; the mirrors themselves stay unreadable to it.
create user monitoring with login password 'to-be-replaced';
grant pg_monitor to monitoring;

insert into migration (migration_label) values ('add-monitoring-user');

COMMIT;
