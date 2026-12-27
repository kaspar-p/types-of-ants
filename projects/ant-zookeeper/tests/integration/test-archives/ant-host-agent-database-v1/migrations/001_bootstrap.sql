BEGIN;
create table migration (
  migration_seq serial primary key,
  migration_label text not null
);
insert into migration (migration_label) values ('bootstrap');
COMMIT;
