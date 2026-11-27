# `ah screenshot`

A way for an agent to look at a frontend page in one command, as the equivalent
of opening a browser. Built only for agents: the output is files and JSON, not
something a human reads.

## Problem

`ah dev <frontend>` runs a Next.js dev server (for ant-zookeeper-fe,
`.anthill/dev.sh` runs `npm run dev` on port 3000). Nothing in `ah` shows what a
page looks like. Checking a UI change took a long chain of separate steps:

- **Finding the browser.** Headless Chrome by its full path
  (`/Applications/Google Chrome.app/Contents/MacOS/Google Chrome`), with
  `--headless=new`, a throwaway `--user-data-dir`, `--window-size` and
  `--virtual-time-budget`. These flags were rediscovered each time.
- **Racing the dev server.** Next compiles a route on its first request. A
  screenshot taken during "Compiling" shows Next's 404 page, which looks like a
  real bug. The only remedy was to request the page with `curl` and shoot again.
- **Separate runs for each kind of output.** The PNG, the DOM (`--dump-dom`),
  and console messages (`--enable-logging=stderr`, filtered out of Chrome's own
  noise) each took another Chrome launch.
- **Dev overlay noise.** Next's dev indicator ("Compiling", "1 Issue") is drawn
  over the page. It hides content, and the issue it counts can only be read by
  clicking it.
- **Guessing the size.** A window too short cuts the page off, a window too tall
  shrinks the image. Reading one region (one table row) meant cropping with
  `sips`, whose crop offsets behave unexpectedly.
- **Finding URLs for interesting states.** Pages like `/deployment/<id>` need an
  ID with the state to check (superseded, failed). That meant reading the
  zookeeper API by hand first.
- **Data to look at.** Showing states that don't exist in the real database
  meant a throwaway Postgres container, seeded by a hand-written script, with
  triggers so the running zookeeper couldn't write to it. Pointing a new build
  at the real database instead would let it change real deployments.

## Design

```
ah screenshot <target> [path ...] [options]
```

`<target>` is a port (`:3000`), a project (`ant-zookeeper-fe`, resolved the way
`ah curl` resolves services), or a full URL. Every `path` is captured in one
browser session. Without `path`, it captures `/`.

For each path it writes, under one output directory (default: a new temporary
directory, its path printed):

- `<slug>.png`: the full page, or the element matched by `--selector`.
- `<slug>.txt`: the visible text, in reading order, without scripts and styles.
  This is often enough to check a change without reading the image.
- `<slug>.json`:
  - HTTP status
  - final URL after redirects
  - console messages by level
  - failed network requests
  - uncaught exceptions
  - Next's dev overlay issues as text
  - the page's width and height

It prints one JSON summary on stdout and exits non-zero when any page:

- has an HTTP status of 400 or more;
- shows Next's not-found or error page;
- has an uncaught exception;
- logs to the console at error level.

### Options

| Option              | Does                                                                                                                                                     |
| ------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `--width 1400`      | Viewport width. The height follows the page unless `--height` is given.                                                                                  |
| `--mobile`          | 390px wide, touch, device scale 3, for checking layouts at phone width.                                                                                  |
| `--selector 'css'`  | Capture only this element, e.g. one table row.                                                                                                           |
| `--wait-for 'text'` | Wait until this text is visible, e.g. a state label that loads late.                                                                                     |
| `--click 'css'`     | Click before capturing, e.g. to open a `<details>` section. Repeatable.                                                                                  |
| `--dark`            | Emulate `prefers-color-scheme: dark`.                                                                                                                    |
| `--out dir`         | Where the files go.                                                                                                                                      |
| `--compare <ref>`   | Capture the same paths from a second server built at a git ref (e.g. `HEAD`) and write side-by-side images, so a change can be reviewed as before/after. |

### Behavior

- **Wait for real content.** Warm each route with a request first and retry
  while Next reports compiling. Then wait for the network to go idle and for
  fonts to load. Never return a screenshot of Next's "Compiling" or not-found
  page for a route that exists.
- **Hide the dev overlay** in the image, but report what it counted in the JSON.
- **Start the server if needed.** If nothing listens on the port and the target
  is a project, run `ah dev <project>` in the background, wait for it, and stop
  it afterwards. If something else is already listening, use it and say so.
- **No state left behind.** Use a fresh browser profile each run, in the output
  directory.

## Data to look at

Screenshots are only as useful as the states on the page. Two additions to
`ah dev` would make realistic data the default instead of a manual setup:

- **`ah dev <project> --throwaway-db`** starts the project's database as a new
  container on a free port, applies its migrations and seed data, and points the
  dev server at it. The container is removed on exit, so the real database is
  never written to.
- **Fixtures by name.** For ant-zookeeper: `--fixture deployments` loads one
  pipeline in each state (active, failed, superseded, finished, unwinding,
  unwound) with real-looking errors. `--fixture copy-real` copies the real
  database's rows into the throwaway one. Fixtures live next to the project's
  migrations, so they are updated with the schema.

To find URLs to capture, `ah screenshot ant-zookeeper-fe --states` would list
one deployment ID per pipeline state, read from the zookeeper API.

## Order

1. `ah screenshot` with the PNG, text and JSON outputs, waiting for the route to
   compile, and hiding the overlay.
2. `--selector`, `--click`, `--wait-for`, `--mobile`.
3. `ah dev --throwaway-db` with fixtures.
4. `--compare <ref>`.
