# ant-lint

The repository's own lints, checked like clippy's. The root `Cargo.toml` names
this library under `[workspace.metadata.dylint]`, so from the repository root:

```sh
cargo install cargo-dylint dylint-link
cargo dylint --all --workspace -- --all-targets
```

It builds against one nightly's compiler internals, pinned in
`rust-toolchain.toml`, so it's outside the workspace.

## error_without_causes

Refuses an error printed with `Display`, in a format string like `{e}` or with
`to_string()`. `Display` prints the outermost message alone: ANT-ERR-028 logged
"enable unit file /home/.../typesofants.slice" for weeks, without the D-Bus
error that said why.

- An `anyhow::Error` prints its causes with `{e:#}`.
- Any other error prints them with `ant_library::errors::chain(&e)`.
- Building an error from another, keep it as the source: `.context(...)`, or
  thiserror's `#[source]`, never `anyhow!("...: {e}")`.

Code meant to print one error alone, like `chain` itself or a message shown to
visitors, casts it to `&dyn Display` first.

## Tests

`cargo test` here runs each `examples/*.rs` and compares its diagnostics with
the `.stderr` beside it.
