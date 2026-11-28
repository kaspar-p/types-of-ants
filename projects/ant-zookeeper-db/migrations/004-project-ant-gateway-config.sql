BEGIN;

insert into project
  (project_id, owned)
values
  ('ant-gateway-config', true)
;

insert into migration (migration_label) values ('project-ant-gateway-config');


COMMIT;
