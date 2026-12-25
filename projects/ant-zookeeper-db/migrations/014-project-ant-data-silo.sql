BEGIN;

insert into project
  (project_id, owned)
values
  ('ant-data-silo', true)
;

insert into migration (migration_label) values ('project-ant-data-silo');


COMMIT;
