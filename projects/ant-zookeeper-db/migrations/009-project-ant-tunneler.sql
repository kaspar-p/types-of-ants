BEGIN;

insert into project
  (project_id, owned)
values
  ('ant-tunneler', true)
;

insert into migration (migration_label) values ('project-ant-tunneler');


COMMIT;
