BEGIN;

insert into project
  (project_id, owned)
values
  ('ant-switchboard', true)
;

insert into migration (migration_label) values ('project-ant-switchboard');


COMMIT;
