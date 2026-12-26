# ant-using-email

It's NodeJS for now, not Rust. I write it faster :shrug:. Node 24 runs the
TypeScript directly, no build step.

## To send emails

1. Put `GMAIL_USER` and `GMAIL_PASSWORD` in `.env.email`.
1. Download the CSV of the emails from SendGrid, save the file as `emails.csv`
   in the `data` directory.
1. Run `npm ci`, then `npm run send` to send the emails. Every address it
   couldn't send to is logged, and it exits with 1 if there was any.
1. You're done!

`npm test` and `npm run typecheck` check it.
