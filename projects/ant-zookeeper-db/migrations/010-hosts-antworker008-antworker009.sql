BEGIN;

-- A fresh database runs the migrations before seed-data, which inserts the architectures, so the
-- hosts' own comes first. seed-data skips it when it's already there.
insert into architecture
  (architecture_id, rust_target, docker_platform, prometheus_os, prometheus_arch)
values
  ('x86_64', 'x86_64-unknown-linux-gnu', 'linux/amd64', 'linux', 'amd64')
on conflict (architecture_id) do nothing
;

insert into host
  (host_id, architecture_id)
values
  ('antworker008', 'x86_64'),
  ('antworker009', 'x86_64')
;

insert into migration (migration_label) values ('hosts-antworker008-antworker009');


COMMIT;
