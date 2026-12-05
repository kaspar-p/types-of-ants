# types-of-ants

## Repository

Never work on a branch, all work should be committed on, and pushed to, only
`main`. This repository adheres strictly to trunk-based development.

## Style: always follow pre-existing patterns

Pre-existing style always takes precedent. Before adding new code, look at how
nearby code is structured and match it exactly.

## Test naming (integration tests)

Name integration tests as `{api}_returns_{status_code}_{case}`, e.g.:

- `stripe_webhook_returns_400_missing_signature`
- `stripe_webhook_returns_200_issuing_authorization_request`

See `ant-host-agent/tests/integration/service.rs` for reference.

## TDD

Always write a failing test before changing the implementation. Never write a
test asserting buggy behavior — only assert the correct end-state. If a correct
test can't be made to fail, fix the testing infrastructure first.

Remove tautological and useless tests that just assert the implementation was
made as intended.

## Naming

Never suffix types with `Info`, `Data`, `Details`, `Item`, or `Object`. If it's
a Job, call it `Job`. If it's a Pipeline, call it `Pipeline`. The type IS the
thing.

## Comments

Never use `// --- Section Title ---` style dividers. If code needs grouping, use
modules or ordering. Comments should explain why, not act as headings.

Don't use ligatures in comments, keep it ASCII.

## Lint suppression

Never use `#[allow(...)]`. Fix the underlying issue instead.

## Operating the fleet

Use `ah` instead of hand-written curls against the fleet. Its logs go to stderr,
so its stdout can be piped.

- `ah logs <service>[:env]` reads a service's logs from ant-sawmill (Loki).
  `env` defaults to prod. Narrow with `--since 6h`, `--grep 'ANT-ERR-14[67]'`,
  `--host antworker004`, `--level error`, `--limit 500`. Lines carry `app`,
  `host`, `level` and `role` (prod, beta, dev or infra) labels.
- `ah tool ant-monitor list|read|write` reads and writes prod's Grafana
  dashboards (ant-monitor-fe), as the agents' service account. Change a
  dashboard with `read <title> > d.json`, edit, `write d.json -m "why"`. Without
  a `uid` the file is a new dashboard. Grafana refuses a write if the dashboard
  changed since the read.
- Log dashboards are `log/<service>` for prod and `log/beta/<service>` for
  beta, each filtered by `role`.

New tools go under `ah tool <name>`.
