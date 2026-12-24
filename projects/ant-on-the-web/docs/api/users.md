# USERS `/api/users`

Accounts, logging in, and each account's emails and phone numbers, as
`src/routes/users.rs` routes them. Every request and response body is JSON.

What each route needs, from `docs/design/authentication-levels.md`:

- **none**: no cookie.
- **weak**: the cookie login and signup set, before two-factor. A full cookie
  works too.
- **full**: the cookie two-factor sets.

## Signing up and logging in

- `POST /signup` (none): `{ username, password, password2 }`. Makes the account
  and sets a weak cookie.
- `POST /login` (none): `{ method: { username } | { email } | { phoneNumber },
  password }`. Sets a weak cookie.
- `POST /logout` (full): removes the cookie.

## Contacts and two-factor

An email or phone number joins an account only once the code sent to it is
entered. Until then it's pending, for as long as the code is valid, 5 minutes.

- `POST /email` (weak): `{ email, forceSend }`. Sends a code to the email
  unless it's already on the account and `forceSend` is false. Answers
  `{ resolution: "added" | "alreadyAdded" }`, and 409 when another account has
  it. With a weak cookie, only an email the account verified, or any while the
  account has none. The code's message says it's for logging in, or, with a full
  cookie and an email not on the account, for adding it.
- `POST /phone-number` (weak): `{ phoneNumber, forceSend }`. The same for a
  phone number.
- `POST /verification-attempt` (weak): `{ method: { email: { email, otp } } |
  { phone: { phoneNumber, otp } } }`. Checks the code, puts the contact on the
  account, and sets a full cookie.
- `POST /remove-contact` (full): `{ method: { email } | { phone } }`. Deletes
  the contact from the account. 400 when it isn't on the account, or when it's
  the account's last verified contact.

## The account

- `GET /user` (full): `{ user, pendingEmails, pendingPhoneNumbers }`, the user
  with their emails and phone numbers, and the contacts sent a code that isn't
  entered yet.
- `GET /user/{user_name}` (full): the same, only for the user's own name.
- `POST /username` (full): `{ username }`. 409 when another user has it.

## Passwords

- `POST /password-reset-code` (none): `{ method: { email } | { phone } }`.
  Sends a code when an account verified the contact, and answers the same
  either way.
- `POST /password-reset-secret` (none): `{ method: { email: { email, otp } } |
  { phone: { phoneNumber, otp } } }`. Answers `{ secret }`, valid 15 minutes.
- `POST /password` (none or full): `{ secret, password1, password2 }`. Without
  a cookie, sets the password of the secret's account and logs it in; with a
  full cookie, sets the user's own and ignores `secret`.

## Newsletter

- `POST /subscribe-newsletter` (none): `{ email }`. Adds the email to the
  newsletter, which belongs to no account. 409 when it's already subscribed.
