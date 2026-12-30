# Printed secrets

secrets-db is the only copy of prod's and beta's secrets, and it lives on one
laptop. Each secret a person creates prints on ant-printing-press's receipt
printer, so a paper copy exists away from the laptop. `ah tool secret backup`
prints an existing one again, the way `/service/bounce` restarts a service
without deploying it.

## Context

- secrets-db is `projects/ant-zookeeper/dev-fs/dev-fs/secrets-db/`, gitignored,
  on the laptop only. Its identity is only in the laptop's Keychain
  (`docs/design/2026-11-15-secrets.md`).
- ant-archive-db's backups are encrypted to the same identity
  (`ah tool secret print-recipient`, `ANT_BACKING_IT_UP_AGE_RECIPIENT`). Losing
  the identity loses the backups too.
- Besides `ah tool secret create`, ant-zookeeper's certificate renewal
  (`tls_cert`, `tls_key`, `routes/cert.rs`) and `ah tool tailnet`'s keys write
  through `SecretStore::write`. Each makes a value a machine can make again.
- ant-printing-press runs in prod only, on antworker005 (`services.json`). It
  drives a USB ESC/POS printer (vendor `0x0483`, product `0x070b`) through the
  `escpos` crate, 32 characters to a line (`src/routes/print.rs`).
- `POST /print/msg` also prints there. ant-on-the-web forwards to it from its
  own `POST /prints/msg`, one a day per logged-in user
  (`ant-on-the-web/src/routes/prints.rs`). No page in ant-looking-pretty calls
  it.
- No service logs request bodies (`ant_library::middleware::http_log_layer`),
  so a printed value never reaches ant-sawmill.

## What prints

Only what a person typed in prints: `ah tool secret create`, after it encrypts
the value. The trigger is in the `create` command, not `SecretStore::write`,
which the machine writers share. The identity prints only when asked, with
`ah tool secret backup --identity`.

## The receipt

```text
================================
  ++ typesofants.org secret ++
env:     prod
name:    jwt
host:    -
format:  text
created: 2026-12-29 18:04 UTC
key:     9b21d4e7
encoding: text

<value, wrapped at 32>
================================
```

`POST /print/secret` takes `secret`, `key` and `value`
(`PrintSecretRequest`). `secret` is `{"kind": "stored", environment, name,
host, format, created}` or `{"kind": "identity"}`, and `value` is base64.

- The value prints as it is when every byte is printable ASCII, a space, a tab
  or a newline. Otherwise it prints as base64 under `encoding: base64`. Only
  the value decides, not its format.
- A field's value longer than its line continues on the next, under the
  first.
- `format` is `create`'s `--format`. `backup` reads it from the anthill.json
  that declares the secret, and prints `-` for a secret none declares.
- `created` is when secrets-db's file for the secret was last written.
- `key` is the first 8 hex digits of the sha256 of the identity's public key,
  as `ah tool secret print-recipient` prints it. The public key itself is about
  1,960 characters (`age1pq1`, ML-KEM-768 and X25519), over 60 lines at 32 a
  line, so every receipt carries its fingerprint instead.

## The identity

```text
================================
  ++ typesofants.org secret ++
name:    secrets-db identity
key:     9b21d4e7

AGE-SECRET-KEY-PQ-1...
================================
```

`key` is the fingerprint of the public key the identity makes, so it matches
the `key` line of every secret receipt encrypted to it, and ant-archive-db's
backups through `ANT_BACKING_IT_UP_AGE_RECIPIENT`.

Recovering from the receipts is a separate mechanism, not part of this design.

## Getting there

- `ah` calls ant-printing-press:prod directly, as `ah curl` does: Consul finds
  the instance, and `ah` presents `user.<$USER>` (`notary::person_files`).
  ant-printing-press's `tls.callers` admits `user.kasparpoland` and
  `service.ant-on-the-web`. Callers are checked per project, not per route.
- Beta's secrets print on prod's printer, the only one. The receipt names the
  environment. The laptop isn't beta, so this doesn't break the rule that beta
  and prod never talk to each other.
- `create` encrypts first, then prints. A failed print is a warning naming the
  `backup` command, and `create` still succeeds.
- Before each receipt, ant-printing-press asks the printer for its status and
  its roll paper sensor's. When the sensor reports the paper's end, it answers
  503 and prints nothing. A printer that answers only the first request prints
  as before.

## `ah tool secret backup`

```sh
ah tool secret backup <env> <name> [--host <host>]
ah tool secret backup --identity
```

The first reads the secret from secrets-db and prints it again, unchanged. The
second prints the identity. `--identity` takes no environment or name. Both are
for a receipt that failed, got lost, or faded. Thermal paper fades in a few
years, faster in heat or light. A failed `backup` is an error.

## Dev and tests

- Only antworker005 has a printer. `ah dev ant-printing-press`'s dev.sh sets
  `ANT_PRINTING_PRESS_RECEIPTS` to `dev-fs/receipts`, and ant-printing-press
  then prints to that file (`roll::ReceiptFile`): the text a receipt would
  show, each line feed a newline, the printer's commands left out.
- `ReceiptFile` answers status requests as an online printer, with paper or,
  for tests, without (`ReceiptFile::out_of_paper`).
- ant-printing-press's `tests/integration/secret.rs` runs its routes on a
  `ReceiptFile` and reads the receipts.
- `ah`'s tests in `anthill/src/cmd/tool/secret.rs` run `create` against
  ant-printing-press's routes and secrets-db with an identity in memory
  (`ant_zookeeper::secrets::memory`).

## Risks

- The identity's receipt reads every secret in secrets-db and every
  ant-archive-db backup. It prints only when asked.
- A receipt is the secret in plaintext. Whoever can reach antworker005's
  printer can read it. Any logged-in user's message from `/prints/msg` comes
  out of the same printer.
- ant-on-the-web can call `/print/secret` too. It can only print what it
  sends, so it can't read a secret through it.
- The value crosses the tailnet and LAN once more, inside mutual TLS.
