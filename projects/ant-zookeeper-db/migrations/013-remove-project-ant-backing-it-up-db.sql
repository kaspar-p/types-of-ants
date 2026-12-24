BEGIN;

-- ant-backing-it-up-db is removed: its revisions, artifacts and pipelines go with it, children
-- first, since no foreign key cascades.
create temporary table removed_revision on commit drop as
  select revision_id from revision where project_id = 'ant-backing-it-up-db';

create temporary table removed_pipeline on commit drop as
  select pipeline_id from pipeline_engine_pipeline
  where project_id = 'ant-backing-it-up-db'
     or revision_id in (select revision_id from removed_revision);

create temporary table removed_node on commit drop as
  select node_id from pipeline_engine_node
  where pipeline_id in (select pipeline_id from removed_pipeline);

delete from pipeline_engine_edge
  where from_node_id in (select node_id from removed_node)
     or to_node_id in (select node_id from removed_node);
delete from pipeline_engine_job where node_id in (select node_id from removed_node);
delete from pipeline_engine_node_event where node_id in (select node_id from removed_node);
delete from pipeline_engine_node where node_id in (select node_id from removed_node);
delete from pipeline_engine_pipeline_event
  where pipeline_id in (select pipeline_id from removed_pipeline);
delete from pipeline_engine_pipeline where pipeline_id in (select pipeline_id from removed_pipeline);

delete from project_secret where project_instance_id in (
  select project_instance_id from project_instance where artifact_id in (
    select artifact_id from artifact
    where revision_id in (select revision_id from removed_revision)));
delete from project_instance where artifact_id in (
  select artifact_id from artifact where revision_id in (select revision_id from removed_revision));
delete from artifact where revision_id in (select revision_id from removed_revision);
delete from revision where revision_id in (select revision_id from removed_revision);

delete from project where project_id = 'ant-backing-it-up-db';

insert into migration (migration_label) values ('remove-project-ant-backing-it-up-db');

COMMIT;
