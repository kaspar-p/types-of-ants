# types-of-ants

## Repository

Commit and push only to `main`. No branches.

A commit's first line is `component: description`, one sentence of at most 72
characters, like `ant-sawmill: run on antworker005`. The detail goes in the
body, after a blank line. `pre-commit install` sets up the hook that checks it.

Fix a bug everywhere it occurs, or move it into one shared utility. Avoid
abandoned software.

## Agent notes

Write to `.agents/` as it happens, not at the end.

- `UNCLEAR.md` holds open questions the tools can't answer. Verified facts go in
  design docs.
- `FRICTION.md` holds every stumble, tagged `env` `bug` `data` `name` or
  `knowledge`. Mark repeats like "Seen 2026-12-23 1x". Delete solved ones.

## Style

Match nearby code. Never hardcode data.

## Consistency

One way to do each thing across the whole repository. Roll changes out
everywhere, or end with steps that do. Strong defaults, rare exceptions, little
configuration. Each feature should leave the system simpler.

## User interfaces

The user decides the shape of CLIs and UIs. Raise those decisions. Never add a
setting where a product decision fits.

## Tests

Before changing behavior, write a failing test. Assert only the correct
end-state. If no correct test can fail, fix the test harness first.

Tests assert properties of behavior that affect our programs. Tests may be
written to check behavior of external programs or interactions, but those should
be deleted afterward. Continuous testing is about ensuring the behavioral
contracts our code is intended to enforce, stays.

Prefer real code over fakes and fakes over mocks. Fakes hold state. Asserting on
calls is mocking. Never mock code in this repository.

Delete tautological tests.

Name integration tests `{api}_returns_{status}_{case}`, like
`stripe_webhook_returns_400_missing_signature`.

## Code

Never suffix types with `Info` `Data` `Details` `Item` or `Object`.

Comments explain why. No section dividers. ASCII only.

Never use `#[allow(...)]`.

## Running locally

`ah dev <project>` starts its dependencies first and logs to
`dev-fs/processes/<project>.log`. Stop one with the `kill` command it prints.

`ah tool ant-data-farm apply-scenario <name>` resets dev users to a scenario.
Each scenario file lists its users' login cookies.
`ah tool ant-archive apply-scenario` does the same for ant-archive-db.

See pages with the Chrome DevTools MCP. Log in by setting `document.cookie`.
Emulate phones at `375x667x1,mobile,touch`.

## Operating the fleet

Use `ah` instead of curl. Run `ah tool <name> --help` for usage.

- `logs` reads Loki
- `metrics` reads Prometheus
- `ant-monitor` edits Grafana dashboards
- `cluster` reads Consul
- `deployments` manages deployments
- `tailnet` manages headscale
- `twilio` reads Twilio
- `db` queries every database read-only
- `secret` manages secrets
- `ant-archive` manages storage nodes and backups
- `notary` manages the CA

`ah curl <service>:<env>/<path>` calls any service.

New tools go under `ah tool <name>` and serve every project.
