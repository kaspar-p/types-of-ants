BEGIN;

insert into project
  (project_id, owned)
values
  ('ant-worker-process-exporter', true)
;

insert into migration (migration_label) values ('project-ant-worker-process-exporter');


COMMIT;
