# types-of-ants

## Repository

Never work on a branch, all work should be committed on, and pushed to, only
`main`. This repository adheres strictly to trunk-based development.

This is a long-lived repository that must be maintained with care. Be complete
in bug fixes, avoid old, legacy, or abandoned software. Bugs with occurrences in
one place should be fixed in all places, or factored into common utilities that
can be fixed in one place.

## Agent notes

Two files in `.agents/` grow as you work, in the same session you hit them:

- `.agents/UNCLEAR.md`: what the existing tools can't tell you, open questions
  about the system. Verified facts go in design docs instead.
- `.agents/FRICTION.md`: every stumble, however small, categorized by:
  - `env` (outside of your control),
  - `bug` (something wrong),
  - `data` (couldn't see something),
  - `name` (misleading name or label),
  - `knowledge` (a fact you learned by being true).

Terms used for two things, names that say something other than what the thing
is, things that weren't what they looked like at first glance, commands that
failed the first time, wrong conclusions you had to take back. Write each one
down when it happens, not at the end.

Look for similar FRICTION items, if the same one already exists then mark it
happening again like "Seen 2026-12-23 1x, 2026-12-24 5x", and so on.

When FRICTION items are solved, delete that entry from the list.

## Style: always follow pre-existing patterns

Pre-existing style always takes precedent. Before adding new code, look at how
nearby code is structured and match it.

Avoid hardcoding anything that's data.

## Consistency, completeness, and consolidation

Prefer single methods of achieving the same goal over multiple. For example,
connecting to databases should either all get host/port from environment
variables, or all from Consul, but no mix of both, as long as the operational
qualities are kept (e.g. if Consul had a database itself).

Multiple systems break in worse ways than single systems, are harder to test,
and fragment agents' and humans' time thinking about them.

When making a change, prioritize consistency in usage, for example by
refactoring the entire repository (not just a project), rolling it to all
services (not just a single service), or if rollout must be partial, including
steps at the end to bring consistency to the system.

Defaults should be extremely strong, exceptions extremely rare, and the system
should converge SIMPLER with new features. This is also why configuration is
somewhat harmful: can we do it all the same?

## User interface and interaction

CLIs (interaction) and UIs (interface) final shape belongs to the prompter, and
decisions in user-affecting surfaces should be raised.

- Never add a setting where a product decision is better. This relates to the
  above, user-interface settings are decisions for the product owner.

## Test naming (integration tests)

Name integration tests as `{api}_returns_{status_code}_{case}`, e.g.:

- `stripe_webhook_returns_400_missing_signature`
- `stripe_webhook_returns_200_issuing_authorization_request`

See `ant-host-agent/tests/integration/service.rs` for reference.

## TDD

Always write a failing test before changing the implementation. Never write a
test asserting buggy behavior — only assert the correct end-state. If a correct
test can't be made to fail, fix the testing infrastructure first.

Prefer testing real code over fakes, but prefer fakes over mocks. Never mock
code in the same repository.

Remove tautological and useless tests that just assert the implementation was
made as intended.

## Naming

Never suffix types with `Info`, `Data`, `Details`, `Item`, or `Object`. Example:
If it's a Job, call it `Job`. The type IS the thing.

## Comments

Never use `// --- Section Title ---` style dividers. If code needs grouping, use
modules or ordering. Comments should explain why, not act as headings.

Don't use ligatures in comments, keep it ASCII.

## Lint suppression

Never use `#[allow(...)]`. Fix the underlying issue instead.

## Running locally

- `ah dev <project>` first starts each project its anthill.json lists under
  `dependencies`, through theirs, like Consul and ant-on-the-web for
  ant-looking-pretty. Each one runs as an `ah dev` of its own, in its own
  process group, so Ctrl+C stops only `<project>`. Its output goes to
  `dev-fs/processes/<project>.log`, and `ah dev` waits until it listens on its
  port.
- `dev-fs/processes/<run>.json` records each `ah dev` that's running. A project
  already running isn't started again: either it's recorded there, or its port
  is taken, like by a database container. Stop a started one with
  `kill -INT -<pid>`, the command it printed.
- `ah tool ant-data-farm apply-scenario <name>` applies the dev database's
  pending migrations, then `projects/ant-data-farm/scenarios/<name>.sql`. A
  scenario puts users in a state worth looking at, and applying it again puts
  them back. Each file's header names its users and their `typesofants_auth`
  cookies, `<username>:<token>`, a full login.
  `ah tool ant-archive apply-scenario <name>` does the same for ant-archive-db,
  from `projects/ant-archive-db/scenarios/`, like `storage-explorer` for
  ant-archive-fe.
- To see a page, use the browser tools from the repository's `.mcp.json`, Chrome
  DevTools MCP running a headless Chrome with a fresh profile. Log in as a
  scenario user by setting `document.cookie` with `evaluate_script`, then use
  `navigate_page` and `take_screenshot`. Headless Chrome's window is never
  narrower than 500px, so see a phone with `emulate`, like
  `viewport: "375x667x1,mobile,touch"` for an iPhone SE, the smallest in use.

## Operating the fleet

Use `ah` instead of hand-written curls against the fleet. Its logs go to stderr,
so its stdout can be piped.

- `ah tool logs <service>[:env]...` reads services' logs, several at once in one
  timeline. `env` defaults to prod. Narrow with `--grep 'ANT-ERR-14[67]'`,
  `--exclude 'ant-monitor|/metrics'`, `--host antworker004`, `--level error`,
  `--limit 500`, and LogQL stages with `--pipeline '| json | status="499"'`.
  `--stats [--by status]` counts lines each step in place of printing them.
  Lines carry `app`, `host`, `level` and `role` (prod, beta, dev or infra)
  labels. A host's own lines are `role="host"`: the kernel's as `app="kernel"`,
  like a disk's errors with
  `ah tool logs kernel:host --host antworker005 --grep 'BTRFS|mmc'`, other
  units' lines but debug under the unit's name, like `logrotate:host`, and
  systemd's own as `systemd:host`, like which timer started what with
  `--grep 'Starting|Finished'`.
- `ah tool metrics` reads ant-monitor (Prometheus), every environment's metrics,
  told apart by `role`. `names 'probe_.*'` lists metrics, `labels probe_success`
  their labels and values, `query '<promql>'` a moment or a range. `--changes`
  prints only the samples that differ from the one before. Alert history is
  `query 'ALERTS' --since 1d --changes`; emails ant-siren sent are
  `query 'increase(alertmanager_notifications_total[10m]) > 0' --since 1d`.
- Both take the same time flags. Logs read the last hour and metrics read now,
  unless given `--since 6h` or a window in UTC,
  `--from '2026-12-05 23:26' --to '2026-12-05 23:28'`. A range takes about 120
  steps, or `--step 1m`.
- `ah tool ant-monitor list|read|write` reads and writes prod's Grafana
  dashboards (ant-monitor-fe), as the agents' service account. Change a
  dashboard with `read <title> > d.json`, edit, `write d.json -m "why"`. Without
  a `uid` the file is a new dashboard. Grafana refuses a write if the dashboard
  changed since the read. A dashboard stays in the folder it was read from;
  `write d.json --folder beta` puts it into that folder, made if there's none.
- `ah tool cluster` reads the Consul cluster (ant-matchmaker) from a server's
  agent, no local client needed. `members` lists every member alive, failed or
  left, with the Raft leader; `services [service...]` each instance's health and
  its failing checks' output, which is what service discovery skips;
  `events --since 1d [--host antworker003]` a timeline of members turning
  suspect, failing, being removed, joining and calling elections, from
  ant-matchmaker's logs, counted per member. `--agent <host>` asks that host's
  agent instead.
- `ah tool deployments` reads ant-zookeeper's deployment API.
  `list [service...]` prints what each service runs and its deployments in
  flight or failed, `show <service|pipe-id>` each step on each host with its
  error and node id, `retry <node-id>` runs a failed step again, and
  `cancel <pipe-id>` stops a deployment. It reaches ant-zookeeper at
  localhost:3235, as `ah deploy` does.
- `ah tool tailnet` reads and changes the tailnet through ant-switchboard's
  (headscale's) API, from anywhere. `list` lists every node, its address, tags
  and when it was last online; `join <name>` makes a single-use key, written as
  a host's `headscale_preauth_key` secret for ant-tunneler's next deploy, or,
  for a user the policy names, as `secrets/dev`'s, which `ah dev ant-tunneler`
  joins this laptop with; `remove <node>` removes a node, like a host that's
  gone; `rotate-api-key` replaces its own API key. Without a working key,
  ant-switchboard's `api-key.sh` makes one on its host
  (`docs/design/2026-12-21-headscale.md`, Operations).
- `ah tool twilio` reads Twilio, which sends the site's texts, with the auth
  token from prod's secrets, and changes nothing. `messages` is the message log
  oldest first, `--since 1h` by default with the logs' time flags, each text's
  direction, status, error code like 30034, numbers and body; texts Twilio
  answers itself, like HELP, show only here, never at the webhook. `webhooks`
  says where incoming texts and status callbacks go, for each messaging service,
  each number and Conversations; `campaign` the 10DLC campaign's status, why it
  was refused, and its keyword replies; `keys` each API key's permissions.
- `ah tool db query '<sql>'` reads ant-data-silo, read-only: every database's
  tables as `<source>.<table>`, like `ant_data_farm.registered_user`, and every
  change to them, with its commit time, as `<source>_changes.<table>`. Columns a
  migration marks `sensitive` aren't there. Both take `--env beta`,
  `--format csv|json` to pipe.
- `ah tool db schema` prints what `ah tool db query` can read, before writing a
  query: each column of every table, its schema, table, type and whether it's
  nullable, from information_schema as the silo's query role sees it, so a
  `sensitive` column never shows. `ah tool db schema <table>`, like `web_action`
  or `ant_data_farm.web_action`, prints only that table's. Changelogs show only
  with `--all`, or named, like `ant_data_farm_changes.web_action`: the table's
  columns after `_committed_at`, `_seq`, `_op` and `_applied_at`.
- `ah tool secret create <env> <name> --format <format> [--host <host>]`
  encrypts a secret read from stdin into ant-zookeeper's secrets-db, to the age
  identity in the macOS Keychain; `ah tool secret read` prints one decrypted. It
  refuses a value that isn't `<format>`, or a format an anthill.json declares
  otherwise for the secret. Every prod and beta secret is a `.secret.age`, and
  ant-zookeeper, `ah run` and `ah tool` read only those.
- Every secret has a format, an anthill.json's `{ "name", "format" }`, one of
  ant-library's `secret::format` types: `text`, `bytes_32`, `user_hash`,
  `user_password`, `host_user_password`, `alias_key`, `pem_certificate`,
  `pem_private_key` and `consul_config`. Code reads one only as its format,
  `load_secret("<name>")?.parse::<format::Text>()?`.
- `ah tool ant-archive derive-node-auth <node>` prints a storage node's
  `ant_archive_storage_auth`, each client's login for it hashed, as
  `projects/ant-archive-storage/clients.json` lists the clients; it's what a
  node outside the fleet, like hisbaan01 or alex01, gets from its owner, out of
  band. `rotate-node-password <node> --client <client>` gives a client a new
  password for one node. `fetch-db-backup [--key <key>]` writes ant-archive-db's
  newest backup, from the storage nodes, decrypted, as SQL to stdout, for
  `projects/ant-archive-db/scripts/restore.sh`.
  `register-external-service <node>` puts a node outside the fleet in the
  catalog, from its
  `projects/ant-archive-storage/external-services/<node>.json`, again after the
  file changes.
- `ah tool secret print-recipient` prints the Keychain identity's public key,
  which secrets are encrypted to, and each environment's
  `ANT_BACKING_IT_UP_AGE_RECIPIENT`, which ant-archive-db's backups are.
- Log dashboards are `log/<service>` for prod and `log/beta/<service>` for beta,
  in the `beta` folder, each filtered by `role` and a `host` selector, and
  `log/host` for hosts' own lines. ant-gateway-config's logs are a panel in
  `log/ant-gateway`. `ah tool ant-monitor delete <title>` removes a dashboard.
- `ah curl <service>:<env>/<path> [curl args]` calls a service found in Consul,
  any instance of it, or one host's with `--host antworker007`, like a service's
  ant-host-agent:
  `ah curl ant-host-agent:infra/service/service --host antworker007 -X DELETE -H 'Content-Type: application/json' -d '{"service_id":"ant-zoo-storage"}'`.
  It needs `ah dev ant-matchmaker client` running.

New tools go under `ah tool <name>`, and power a capability every project
shares, like logs and metrics, rather than one project.
