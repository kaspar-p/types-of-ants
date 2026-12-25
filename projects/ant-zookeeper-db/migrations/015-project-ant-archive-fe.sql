BEGIN;

insert into project
  (project_id, owned)
values
  ('ant-archive-fe', true)
;

insert into migration (migration_label) values ('project-ant-archive-fe');


COMMIT;
