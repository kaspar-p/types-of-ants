# Primary contact

Two-factor sends its code to the account's primary contact without asking
where, so logging in asks only for the code. Forgot-password names its contact
as an email or a phone number, picked, not guessed from an `@`.

## How it works

### The primary

`registered_user.primary_email` and `primary_phone_number` (migration 049) name
one contact on the account, never both (`one_primary_contact`). Each is a
foreign key on `(user_id, contact)` into `registered_user_email` or
`registered_user_phone_number`, `on delete set null` of only that column, so a
primary is always on its own user's account, and removing it clears it. The
view `registered_user_with_contacts` reads both, and `User::primary_contact` is
a `VerificationMethod`, `{ email } | { phone }`, or none.

The migration made each user's first verified contact still on their account,
by `verified_at`, their primary. A user with only unverified contacts has none.

It changes:

- `POST /api/users/verification-attempt` makes the contact the primary when the
  account has none: the first contact a new account verifies.
- `POST /api/users/remove-contact` removing the primary makes another verified
  contact the primary.
- `POST /api/users/primary-contact` (full cookie) makes a verified contact on
  the account the primary, from the profile's "make primary".

### Two-factor

`POST /api/users/two-factor-code` (weak cookie) sends a `TwoFactor` code to the
primary and answers where, masked by `MaskedContact`: an email's first letter
and domain, `e•••@domain.com`, or a phone number's last four digits. A weak
cookie only proves the password, so it never learns the whole contact. With no
primary it sends nothing and answers `sentTo: null`.

`verification-attempt` takes `{ primary: { otp } }`, checked against the
primary as `{ email }` or `{ phone }` would be.

`/login/two-factor` (`src/app/login/two-factor.tsx`) asks for the code once it
mounts, guarded against development's second effect run, which would cancel
the first code, and says "we emailed a one-time code to e•••@domain.com." or
"we texted a one-time code to your phone number ending in 3333.". "send a new
code" sends another, and "send it somewhere else?" opens the form choosing an
email or phone number, as it was before. That form opens instead when there's
no primary, when sending failed, saying why, and with `?choice=phone` or
`?choice=email`, which Twilio's 10DLC reviewers are sent to.

### Forgot password

`src/app/login/forgot-password/page.tsx` and two-factor's form share
`ContactFields`: a select of email or phone, the contact with that method's
placeholder, and `SmsConsent` under a phone number.

## Problems

- **Each visit to `/login/two-factor` sends a code.** Reloading sends another
  and cancels the last. Throttling is per IP across `/api`.
- **Dev sends real codes.** ant-on-the-web's dev senders are Mailjet and
  Twilio, so a scenario's `example.com` and `555` contacts never get one; log
  in to two-factor with a contact of your own made primary.
