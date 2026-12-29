# GitHub stats card

kaspar-p's GitHub profile README shows a stats card with a letter rank like
"A+". The card is an image from the shared public instance of
github-readme-stats, which runs on Vercel. That instance is overloaded because
every profile that copied the snippet uses it, so the card often doesn't load.
This design serves a typesofants card instead, for any GitHub user: their best
stats, their grade, a random ant, and a pixel ant wandering over it.

## Today

- ant-on-the-web serves `/api` publicly on `typesofants.org` and
  `www.typesofants.org` (`ant-on-the-web/anthill.json`, `routing`).
  ant-gateway-config turns those routes into ant-gateway's nginx servers.
- prod runs ant-on-the-web on antworker001 and antworker004, and beta runs it on
  antworker002 (`services.json`). nginx balances requests between a project's
  hosts (`ant-gateway-config/src/render.rs`).
- Every `/api` route goes through a per-IP throttle
  (`ant-on-the-web/src/lib.rs`, `GovernorConfigBuilder`, keyed by
  `ThrottleExtractor` on `X-Real-IP`).
- ant-on-the-web stores its state in ant-data-farm's Postgres, through
  `AntDataFarmClient` (`src/state.rs`, `dao`). Schema changes are numbered files
  in `ant-data-farm/migrations/`.
- ant-on-the-web reaches outside APIs through a trait in `src/clients/`
  (`SmsSender`, `EmailSender`). The real client takes the API's base URL, so
  tests point it at a stand-in server (`tests/integration/sms.rs`,
  `fake_twilio`).
- Secrets are listed in a project's `anthill.json` `secrets` and loaded with
  `ant_library::secret::load_secret` (`src/clients/sms.rs`).
- ant-on-the-web keeps the released ants in memory (`src/released_ants.rs`).
- No project talks to GitHub's API.

## Problems

- The card depends on a free instance that anyone can overload. When it's down,
  the profile shows a broken image.
- Deploying our own copy of github-readme-stats would add a Node service and a
  Vercel account to a fleet where every other service is Rust built by anthill.

## Design

### The route

`GET /api/github/stats?username=<user>` returns that user's card as
`image/svg+xml` (`ant-on-the-web/src/routes/github.rs`). It's under `/api`,
which ant-on-the-web already serves publicly, so it needs no route of its own.
A username GitHub couldn't have, by its login rules, is a 404 without asking.

The README embeds `https://www.typesofants.org/api/github/stats?username=<user>`.
It uses www because the apex 301s to www.

### The card

GitHub shows a README image with `<img>`, so the card is one SVG with no script.
Everything that moves is SVG animation. It looks like typesofants.org: serif
text, black on white, and the front page's gold banner.

From top to bottom:

- The username as the heading.
- Four stats in two rows of two, each written as an ant, like "ant who made
  **1,204** commits". Each fits one column, so any four can be shown.
- A gold banner that scrolls without a break, like the front page's. It
  alternates "grade **A**" and "a random ant: **<ant>**", a released ant picked
  from the ones ant-on-the-web keeps in memory.
- A top-down pixel ant on a 17x21 grid. It has two frames that alternate its
  legs in a tripod gait, and it wanders over the whole card along one path.

The server places text with the serif font's metrics, so the banner's items are
spaced evenly and loop without a jump.

### The stats

One GraphQL query for `user(login:)` gets every stat:

| Stat                      | Field                                                                 | On the card                     | Typical         |
| ------------------------- | --------------------------------------------------------------------- | ------------------------------- | --------------- |
| Commits, last year        | `contributionsCollection.totalCommitContributions`                    | ant who made **n** commits      | upstream median |
| PRs opened                | `pullRequests.totalCount`                                             | ant who opened **n** PRs        | upstream median |
| Issues opened             | `issues.totalCount`                                                   | ant who filed **n** issues      | upstream median |
| Reviews, last year        | `contributionsCollection.totalPullRequestReviewContributions`         | ant who reviewed **n** PRs      | upstream median |
| Stars on their repos      | sum of `stargazerCount` over `repositories(ownerAffiliations: OWNER)` | ant with **n** stars            | upstream median |
| Followers                 | `followers.totalCount`                                                | ant with **n** followers        | upstream median |
| Days with a contribution  | days above 0 in `contributionsCollection.contributionCalendar`        | ant who showed up **n** days    | 100             |
| Longest streak, last year | longest run of such days                                              | ant who kept at it **n** days   | 10              |
| Contributions, last year  | `contributionCalendar.totalContributions`                             | ant who did **n** things        | 400             |
| PRs merged                | `pullRequests(states: MERGED).totalCount`                             | ant who merged **n** PRs        | 40              |
| Repos contributed to      | `repositoriesContributedTo.totalCount`, their own repos excluded      | ant who helped **n** repos      | 10              |
| Repos owned               | `repositories(ownerAffiliations: OWNER, isFork: false).totalCount`    | ant who built **n** repos       | 20              |
| Forks of their repos      | sum of `forkCount` over the same repositories                         | ant who got forked **n** times  | 10              |
| Sponsors                  | `sponsors.totalCount`                                                 | ant with **n** sponsors         | 1               |
| Years on GitHub           | from `createdAt`                                                      | ant who's been here **n** years | 5               |

The card shows the four stats with the highest count divided by typical. That
order is the same as ranking by percentage difference from typical. Ties go to
the stat higher in the table. A stat at 0 is shown only if fewer than four are
above 0. The six with an upstream median use the median from upstream's
`calculateRank`. The other typical values are a first guess, in one table in the
code, to be tuned once real cards show up.

The grade is upstream's `calculateRank`, ported to Rust over its own six stats,
with its weights, medians and letter thresholds copied from its source. The
letter matches what the old card showed for the same numbers. Upstream is MIT,
so the port credits it.

### Caching

The cache holds a user's numbers in ant-data-farm, not the rendered SVG. A new
migration adds the table:

```sql
create table github_stats (
  username text primary key,
  stats jsonb not null,
  fetched_at timestamptz not null
);
```

- Every ant-on-the-web instance reads the same row. A user costs about one
  GitHub query an hour, however many instances run.
- A request whose row is less than an hour old renders from the row. An older
  row is fetched again and written back. Two instances may both refresh the same
  row in the same moment. That costs one extra query and nothing breaks, so
  refreshes are not coordinated.
- If GitHub fails or is rate-limiting, the route renders the stored row, however
  old it is. The failure is logged at error level, which `{service}.log.errors`
  already alerts on. A user with no stored row gets 503.
- A user GitHub doesn't know gets 404, and nothing is stored for them.
- The row holds every stat in the table. Which four show is decided when the
  card is rendered, so changing a typical value needs no refetch.
- The row survives deploys, which restart every instance. A card that was
  rendered once keeps rendering through a GitHub outage that happens during a
  deploy.
- The response sets `Cache-Control: public, max-age=3600`, so Cloudflare and
  GitHub's image proxy (camo) answer most views themselves. The random ant
  changes when the cached image does, about once an hour.

The public token allows 5,000 GraphQL points an hour, and every user but the
broad token's owner shares them. If those run out, every stored card still
renders from its row. Only users with no row get 503 until the hour resets.

### Client

`src/clients/github.rs` has the `GitHubStats` trait and `GitHub`, the real
client. `GitHub::new()` asks `https://api.github.com`, written in the code, and
`GitHub::at(url)` asks a stand-in, for tests. It uses two
fine-grained personal access tokens, text secrets in
`ant-on-the-web/anthill.json`:

| Secret                    | Access                                                                                  | Used for                   |
| ------------------------- | --------------------------------------------------------------------------------------- | -------------------------- |
| `gh_card_api_token`       | Public repositories, read-only, no permissions                                          | Every user but its owner's |
| `gh_card_api_token_broad` | All of its owner's repositories, read-only Contents, Issues, Pull requests and Metadata | Its owner's card           |

GitHub counts a user's contributions as the token's owner sees them. If the
broad token served everyone, a collaborator on one of the owner's private
repositories would have that private activity counted on their public card. So
the broad token only serves its owner. The first card asks GitHub for the broad
token's `viewer { login }`, and the client keeps it, so ant-on-the-web starts
while GitHub is down. A request for that login uses the broad token, and every
other login uses the public one. If GitHub can't say who owns it, every card
uses the public one. The owner's card counts
the owner's private contributions, which the public instance's tokens couldn't
see, so its numbers and rank can be higher than the old card's.

The two tokens have separate rate limits. Other people's cards can't use up the
owner card's budget.

This adds one outbound destination, `api.github.com:443`, from ant-on-the-web.
The egress record (`2026-12-22-egress.md`) will list it.

### Tests

`tests/integration/github.rs` runs the route against `TestGithubStats`
(`fixture_github.rs`), a stand-in that holds the users it knows, as each token
sees them, and can be told it's down:

- `github_stats_returns_200_svg_card`
- `github_stats_returns_200_grade`
- `github_stats_returns_200_four_stats_furthest_above_typical`
- `github_stats_returns_200_zero_stats_only_when_fewer_than_four_above_zero`
- `github_stats_returns_200_released_ant`
- `github_stats_returns_200_stored_stats_within_an_hour`
- `github_stats_returns_200_fresh_stats_after_an_hour`
- `github_stats_returns_200_stored_stats_when_github_is_down`
- `github_stats_returns_503_github_is_down_for_new_user`
- `github_stats_returns_404_unknown_user`
- `github_stats_returns_404_not_a_github_login`
- `github_stats_returns_200_private_view_only_for_its_owner`
- `github_stats_returns_200_same_stats_for_any_case`

`tests/integration/github_client.rs` runs `GitHub` against a stand-in GraphQL
server that answers GitHub's recorded answers (`test-static/github_stats.*.json`)
by token: user stats, an unknown user, a rate limit, the broad token's owner, and
the broad token's view.

## Steps

1. Add the migration, the `GitHubStats` client, the route and the tests.
2. Store `gh_card_api_token` and `gh_card_api_token_broad` for beta, as prod
   has them.
3. Deploy ant-data-farm, which applies the migration, then ant-on-the-web, and
   check `https://www.typesofants.org/api/github/stats?username=kaspar-p`
   renders.
4. Change the profile README's image URL to point at it.
