BEGIN;

insert into project
  (project_id, owned)
values
  ('ant-worker-ebpf-exporter', true)
;

insert into migration (migration_label) values ('project-ant-worker-ebpf-exporter');


COMMIT;
