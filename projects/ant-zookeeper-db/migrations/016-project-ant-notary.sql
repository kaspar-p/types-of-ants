BEGIN;

insert into project
  (project_id, owned)
values
  ('ant-notary', true),
  ('ant-notary-db', true),
  ('ant-notary-agent', true)
;

insert into migration (migration_label) values ('project-ant-notary');


COMMIT;
