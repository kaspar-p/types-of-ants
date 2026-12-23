# Fewer database round trips

A request to ant-on-the-web waits on Postgres only for the queries its handler
needs. Middleware that runs on every request no longer queries the database on
the request's path, a user is looked up once per request, and a handler asks
Postgres for the rows it returns instead of filtering a larger set in Rust.

## Today

- Every query is its own round trips: a DAO calls `client.query(sql, ..)` with
  a string, so tokio-postgres prepares an unnamed statement and waits, then
  binds and executes it and waits again. Postgres plans each one anew.
- `x_ant_middleware` (`ant-on-the-web/src/middleware.rs`) wraps every route,
  `/ping` and the static fallback included. After the handler it runs
  `get_random_released_name` (`select ant_content from ant_release order by
  random() limit 1`, `ant-data-farm-client/src/dao/daos/ants.rs`) and puts the
  name in the response's `x-ant` header.
- `telemetry_cookie_middleware` (`ant-on-the-web/src/routes/lib/telemetry.rs`)
  also wraps every route. Before the handler it calls `optional_authenticate`:
  the user by id when the request carries an auth cookie, otherwise the
  `nobody` user by name. Only then does it spawn the task that inserts the
  request's `web_action` row.
- Handlers authenticate again with the same cookie: `released_ants` calls
  `optional_strict_authenticate`, and the routes behind `authenticate` and
  `authenticate_admin` look the user up once more. `AuthClaims` is extracted
  from the cookie in the middleware and again in the handler.
- `unreleased_ants` and `declined_ants` (`ant-on-the-web/src/routes/ants.rs`)
  read every ant through `AntsDao::get_all`, five left joins over all
  suggestions, and keep one status in Rust before paging. `AntsDao::
  get_all_released` filters `get_all` the same way. `declined_ants` panics on a
  negative page.
- `latest_ants`, which the home page waits on, reads the latest release, then
  its ants: two queries one after the other.
- `AntsDao::get_one_by_id` joins `favorite` on the ant's creator, so it returns
  a row for each of the creator's favorites, with one of their `favorited_at`.
- ant-library's pool (`ant-library/src/db.rs`) has bb8's defaults: no idle
  connections kept, and one idle for 10 minutes is closed, so a request after a
  quiet spell waits for a connection to open and log in.
- Nothing times a query as the service sees it. Postgres's own statistics leave
  out the network and the CPUs of both hosts.

## Plan

### 1. x-ant from memory

ant-on-the-web's state holds up to 500 released ant names, read with one query
at startup. `x_ant_middleware` takes a name from it without waiting on Postgres.
When the names run out, a background task reads the next 500 and the middleware
keeps answering from what's left meanwhile; a response that finds none sends no
`x-ant`, as it does today when there's no released ant. The names live in the
state, not a process-wide static, so each test's server has its own.

### 2. The web_action row's user, looked up in its own task

`telemetry_cookie_middleware` spawns its task first and runs the handler. The
task looks the user up, by the cookie's id or as `nobody`, and inserts the same
`web_action` row as today. A failed lookup is logged as ANT-ERR-119 there and
the row isn't written, as today, but the request no longer waits on it.

### 3. One user per request

The request's user is looked up once, from the cookie's claims, and handed to
the handler as part of its input: an extractor that the middleware fills and
that handlers take in place of looking the user up from `AuthClaims`
themselves. `authenticate`, `authenticate_admin`, `optional_authenticate` and
`optional_strict_authenticate` keep their rules (weak claims are no
authentication, tampered claims are refused) and read that user. The `nobody`
user is read once, by the first request that needs it, and kept by `UsersDao`.

### 4. Filtered in SQL

Each status has its query, joining only the tables that status needs, with
`where` and paging in SQL: `AntsDao::get_unreleased(limit, offset)` and
`get_declined(limit, offset)` for `unreleased_ants` and `declined_ants`, and
`get_all_released` through `get_released`. Unreleased ants come newest first,
declined ants most recently declined first. A page past the end or before the
first is `NoSuchPage`, and `declined_ants` reads one more than a page to say
whether there's a next. `get_all` stays for `all_ants`.

### 5. The latest release with its ants

`AntsDao::get_latest_released` reads the latest release and its ants in one
query, for `latest_ants`. `get_released` no longer takes a release, which drops
its `$2 is null or` clause. `get_one_by_id` doesn't join `favorite`: nothing
asks it for one user's.

### 6. Connections open before they're needed

The pool keeps `MIN_IDLE_CONNECTIONS` (2) open while idle and replaces them in
the background. Migrations run on a connection of their own before the pool
opens them, because `001_bootstrap_schema.sql`'s `alter database ... set
search_path` reaches only sessions opened after it.

### 7. A query's time, measured

`PostgresManager` stamps a connection as bb8 hands it out (`is_valid`) and
records how long it was held as bb8 takes it back (`has_broken`), into
`ConnectionPool::held_seconds`. `register_pool` exports it as
`{service}_db_pool_held_seconds`, and Ops' Backend row graphs its p50, p90 and
p99, from buckets sqrt(2) apart (see
2026-12-23-page-time-instrumentation.md).

## Tests

The integration tests pin how many connections a request checks out, and each
change above has its own:

- `ants_total_returns_200_taking_two_database_connections`,
  `version_returns_200_taking_one_database_connection`,
  `ants_released_ants_returns_200_looking_up_the_user_once`,
  `ants_total_returns_200_with_an_x_ant_header_after_its_names_run_out` and
  `ants_latest_ants_returns_200_taking_two_database_connections`.
- `ants_unreleased_ants_returns_200_newest_unreleased_ant_first`,
  `ants_unreleased_ants_returns_404_past_its_last_page`,
  `ants_declined_ants_returns_200_most_recently_declined_first`,
  `ants_declined_ants_returns_200_with_a_next_page_until_its_last` and
  `ants_declined_ants_returns_404_negative_page`.
- ant-data-farm's
  `get_one_by_id_reads_the_ant_once_without_its_creators_favorites`.
- ant-library's `pool_opens_its_idle_connections_after_migrations_before_any_request`
  and `metrics_returns_200_db_pool_connection_held_seconds`.
