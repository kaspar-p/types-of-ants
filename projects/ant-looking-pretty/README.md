# ant-on-the-web website

It's a NextJS project that statically compiles to HTML, CSS, and JavaScript to
be served. The `ant-on-the-web` server is the companion, and needs to be
accessible for the production and development runtime.

## Usage

To compile the server into HTML, CSS, and JavaScript, run:

```bash
npm run build
```

## Developing

See the [Developer Guide](../../../docs/developer-guide.md).

## Testing

- `npm test`: unit tests.
- `npm run test:integration`: the built site behind a real Consul agent and a fake
  ant-on-the-web, checking its metrics, logs and backend calls.
- `npm run test:e2e`: Playwright clicking through the built site in Chromium, with
  ant-on-the-web a fixture (`tests/e2e/site.ts`) behind a gateway like prod's.
  `npx playwright test --update-snapshots` records new screenshots when a change to
  how a page looks is meant. Run `npx playwright install chromium` once first.
