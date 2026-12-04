BEGIN;

insert into project
  (project_id, owned)
values
  ('ant-siren', true)
;

insert into migration (migration_label) values ('project-ant-siren');


COMMIT;
