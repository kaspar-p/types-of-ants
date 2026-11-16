# Friction

What got in the way of a fast agentic frontend loop (run the stack, seed data,
look at the page, change code, look again). Gathered while getting
ant-zookeeper-fe running locally on 2026-11-15. Most impactful first.

## Running the stack safely

- [ ] **Dev and prod zookeeper share one database.** `secrets/dev/build.cfg`
      and `dev-fs/dev-fs/envs/prod.build.cfg` both point at `localhost:3234`,
      the container that holds the real deployment state. There is no dev
      database, so `ah dev ant-zookeeper` acts on real pipelines.
      Want: a separate dev database (own container, port and data directory).
- [ ] **A local backend can deploy to real hosts.** The dev backend loads the
      real `services.json`, short host IDs like `antworker001` resolve on the
      laptop, and ant-host-agent answers on 3232. Anything pending would be
      replicated and deployed for real.
      Want: dev mode uses a dev `services.json` with fake hosts, or a dry-run
      host agent client.
- [ ] **The tick can't be turned off.** `main.rs` always POSTs
      `/deployment/iteration` every 2 seconds. Looking at a UI with seeded
      in-progress states needed database triggers that make the legacy engine's
      writes fail.
      Want: an env flag such as `ANT_ZOOKEEPER_TICK=off`.
- [ ] **`ah dev` can't take env overrides.** Values from `build.cfg` replace the
      parent environment, so pointing the backend at another database port meant
      bypassing `ah` and running the binary with the config sourced by hand.
      Want: process env wins over `build.cfg`, or `ah dev --env KEY=VAL`.

## Getting data to look at

- [ ] **No throwaway database command.** Making an isolated database meant
      `docker inspect` on the real container to find its image, env vars and
      secret mounts, then rebuilding them by hand in `docker run`.
      Want: `ah dev ant-zookeeper-db --ephemeral --port N`.
- [ ] **No seed data for UI states.** Showing in-progress, failed and finished
      states meant reading engine internals: the byte-exact serde JSON of
      events, and that a failure only shows when a successful job produced the
      `*Started` event. Then hand-written SQL.
      Want: a demo seed (`ah seed ant-zookeeper --demo`) covering every state,
      for both engines.
- [ ] **`init-pipelines` stops partway** with "No such host.", because the seed
      in `ant-zookeeper-db/seed-data` has no rows for antworker008 or 009. The
      real database is missing them too.
      Want: seed hosts generated from `services.json`.
- [ ] **No quick `psql`.** Queries went through
      `docker exec … psql -U "$(cat /run/secrets/…)"`.
      `connect_monitoring.sh` only connects as the monitoring user.
      Want: `ah psql ant-zookeeper-db [--ephemeral]`.
- [ ] **No list endpoint for the new engine.** There is no `GET /projects`.
      Seeing every project meant looping over `services.json` and calling
      `GET /projects/{id}` for each.

## Seeing the page

- [ ] **No browser an agent can drive.** Only the Chrome CLI
      (`--headless --screenshot`, `--dump-dom`): no clicking or navigation, a
      fixed viewport, and cropping with `sips` after guessing pixel offsets from
      a downscaled image.
      Want: a checked-in Playwright script, such as
      `ah screenshot <url> [--selector css] [--click css]`, or the built-in
      browser.
- [ ] **The first render showed stale data.** Next's fetch cache
      (`revalidate: 2`, stale-while-revalidate) served data from an earlier
      session: a pipeline ID and revisions present in neither database. Every
      capture had to be taken twice.
      Want: `cache: "no-store"` in dev, or `dev.sh` clears
      `.next/dev/cache/fetch-cache`.
- [ ] **The frontend hardcodes `http://localhost:3235`.** It can't point at a
      backend on another port, so the throwaway backend had to take 3235.
      Want: an env var for the API base URL.

## Finding things

- [ ] **I wrongly concluded `ah dev ant-zookeeper-fe` didn't work.** My search
      didn't include `.anthill/dev.sh`, and nothing lists which projects `ah dev`
      supports.
      Want: `ah dev --list`, or a table in `docs/developer-guide.md`.
- [ ] **The test baseline was red.** 2 unit and 14 integration tests in
      ant-zookeeper failed before any change, so the suite couldn't show whether
      a change broke something.
      Want: CI running `cargo test -p ant-zookeeper` on `main`.
- [ ] **Secrets live inside the repo tree.** `secrets/` and `dev-fs/…/secrets-db`
      sit next to code, so agent tooling refuses or asks before broad listings
      or greps. That slows down even safe reads like "which `build.cfg` sets
      this port".
      Want: secrets outside the working tree, or configs that hold no secrets
      in their own directory.

## Noise

- [ ] **Consul health errors every tick.** With no local ant-matchmaker, the dev
      backend logs `ANT-ERR-045` and `ANT-ERR-046` continuously, which buries
      real errors when grepping.
      Want: `ah dev` starts the matchmaker, or the dev backend skips service
      registration when it's absent.
