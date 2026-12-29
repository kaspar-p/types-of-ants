BEGIN;

-- ant-measuring-the-database logs in by its certificate, as the role its tls.callers entry gets,
-- so the monitoring login the earlier migration made has nothing left to do.
drop owned by monitoring;
drop role monitoring;

insert into migration (migration_label) values ('drop-monitoring-user');

COMMIT;
