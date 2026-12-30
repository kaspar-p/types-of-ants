BEGIN;

-- Only people log in as the query role, through the hand's /query, which answers them Postgres's
-- error. A mistake of theirs, like a misspelled column, isn't the silo's error: written to its log
-- at error, it alerted as ant-data-silo.log.errors. Its fatal errors are still written.
alter role ant_data_silo_query set log_min_messages = fatal;

insert into migration (migration_label) values ('quiet-query-role-errors');

COMMIT;
