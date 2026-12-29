BEGIN;
insert into migration (migration_label) values ('as ' || current_user);
COMMIT;
