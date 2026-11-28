BEGIN;

-- The pipeline_engine_* tables replaced the static pipelines, their stages and host groups, and
-- the deployment event log.
drop table deployment_pipeline_stage_host_group;
drop table deployment_pipeline_stage_edge;
drop table deployment_pipeline_stage;
drop table deployment_pipeline;
drop table host_group_host;
drop table host_group;
drop table deployment_job;
drop table deployment;

insert into migration (migration_label) values ('drop-legacy-pipelines');

COMMIT;
