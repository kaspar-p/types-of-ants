BEGIN;

insert into project
  (project_id, owned)
values
  ('ant-gateway-metrics', true)
;

insert into migration (migration_label) values ('project-ant-gateway-metrics');


COMMIT;
