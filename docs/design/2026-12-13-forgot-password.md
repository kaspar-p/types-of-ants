# Forgot password

Issue #3148, and #3160. A user who forgot their password types the email or
phone number they verified, gets a one-time code, types it in, sets a new
password, and is logged in. Two-factor at signup and login works by email.

Twilio doesn't deliver texts until the number passes its 10DLC registration,
so email is the method that has to work end to end. Phone keeps the same code
paths and starts working when Twilio does.

## Today

### Resetting a password

Three calls from `/login/forgot-password`
(`projects/ant-looking-pretty/src/app/login/forgot-password/page.tsx`):

1. `POST /api/users/password-reset-code` with `{ username, phoneNumber }`. If
   the user has that number in `registered_user_phone_number`, ant-on-the-web
   texts a code with `two_factor::resend_phone_verification_code`. It answers
   200 either way, so it never tells whether a user exists.
2. `POST /api/users/password-reset-secret` with `{ phoneNumber, otp }` checks
   the code with `receive_phone_verification_code_for_anyone` and returns a
   15-minute JWT, `PasswordResetClaims { sub, exp, phone_number }`.
3. `POST /api/users/password` with `{ secret, password1, password2 }` overwrites
   the password of the JWT's `sub`. The page then links back to `/login`, where
   the user logs in and does two-factor again.

Steps 1 and 2 take only a phone number.
`receive_email_verification_code_for_anyone` exists for email and nothing calls
it.

### Two-factor

`/login/two-factor` (`projects/ant-looking-pretty/src/app/login/two-factor.tsx`)
defaults to email. "send" calls `POST /api/users/email` with `forceSend`, which
sends a code to an email on the account and starts a new `verification_attempt`
row. "submit" calls `POST /api/users/verification-attempt`, which marks that row
`is_verified` and sets the full auth cookie. Every login that passes two-factor
leaves one more verified row for that email.

`is_email_verified` and `is_phone_number_verified`
(`projects/ant-data-farm-client/src/dao/daos/verifications.rs`) count the
verified rows and return `len() == 1`. From a user's second login by email on,
that email reads as unverified:

- If it was their only verified method, `authenticate_or_weak_matching_method`
  sees no verifications and lets a weak cookie use any email or number, which
  is #3107's hole, open for every returning user.
- If they have another verified method, the email they log in with is refused
  as unverified (401).

### Contacts nobody verified

`subscribe_email` adds an email to `registered_user_email` without a code, so
a user's email list holds addresses nobody proved they read, as in #3160.
Reset step 1 checks that list, not whether the contact was verified.

### Other problems

- **Texts go to one number.** `Sms::send_msg`
  (`projects/ant-on-the-web/src/clients/sms.rs`) sends every message to
  `+19704812142` with the body `"hello"`, ignoring `to_phone` and `content`,
  since `3f9f400` (2025-06-15). The tests replace `Sms` with `TestSmsSender`,
  so nothing covers it.
- **Codes are in the logs.** `send_email_verification_code` and
  `send_phone_verification_code` log the plaintext code at `info`
  ("Starting ... with {otp}"), which ant-sawmill keeps. Anyone reading
  ant-on-the-web's logs can finish someone else's login or reset.
- **The reset secret is a weak login.** `PasswordResetClaims` is signed with
  the same key as the auth cookie, and `AuthClaims` ignores unknown fields and
  defaults `needs_2fa` to true, so a reset secret set as `typesofants_auth` is
  a weak session. It also works any number of times in its 15 minutes.

## Plan

### Verified means verified once

`is_email_verified` and `is_phone_number_verified` return whether any verified
row exists for the user and contact (`select exists (...)`). The failing test
logs in twice with email two-factor and expects the third login's
`POST /api/users/email` to send a code.

### Two-factor by email

Nothing else in the two-factor routes changes. With verified rows counted
right, `POST /api/users/email` refuses an email on the account that was never
verified with the 401 the page already shows as "unverified email", and sends
to one that was. #3160's report is covered by a test of that end state, not by
new behavior.

The login code's email body stays "a login or sign-in request generated a
one-time code".

After a code is accepted the page calls `resetUser()`, `router.refresh()`, then
`push("/")`. The push drops the refresh, and the root layout, which holds the
user, doesn't render again on a client navigation, so home shows logged out
until a reload. The page pushes first and refreshes after.

### Forgot password by contact

Steps 1 and 2 take the contact as the two-factor code already names one, and
no username: step 1 a `VerificationMethod`, step 2 a `VerificationSubmission`,
as `/verification-attempt` takes.

```json
{ "method": { "email": "a@b.c" } }
{ "method": { "phone": "+1..." } }
{ "method": { "email": { "email": "a@b.c", "otp": "ant-abcde" } } }
```

Step 1 finds the user with `get_one_by_email` or `get_one_by_phone_number`,
which are unique across users, and sends a code only when that user verified
the contact. It still answers 200 otherwise. Email codes go out through
`resend_email_verification_code` with a subject and body that say a password
reset asked for them, so the two send functions take a `CodePurpose`,
`TwoFactor` or `PasswordReset`, which picks the message.

Step 2 checks the code with `receive_email_verification_code_for_anyone` or
its phone twin and returns the secret, only if the contact is on the user's
account. A code sent to an email the user is still adding proves nothing about
the account yet.

Step 3, on success, sets the full auth cookie with `make_auth_cookie`: the
user proved a verified contact and knows the new password, which is what login
and two-factor prove. The page goes to `/` and refreshes, as the two-factor page
does.

The page has one field, "your email or phone number", the frontend sends
`email` when the text has an `@` and `phone` otherwise, and step 2 says where
the code went.

### The secret

`PasswordResetClaims` gets an `aud` of `password-reset`, decoded with
`jwt::decode_jwt_for_audience`. `decode_jwt`, which decodes cookies, sets no
audience, and jsonwebtoken refuses a token with an `aud` when none is expected,
so a reset secret is never a cookie. Cookies keep having no `aud`.

The secret carries `make_token_hash` of the user's `password_hash` when it was
made. `password` refuses it once the hash no longer matches, so it works once.

### Logs

The two `info!` lines stop printing the code. `attempt_verification`'s
"comparing attempt to {otp}" prints the stored hash; it stops too.

### Texts

`Sms::send_msg` sends `to_phone` and `content`. `Sms` sends with `reqwest`
instead of the `twilio` crate, which hardcodes `https://api.twilio.com`: one
form `POST` to `{base}/2010-04-01/Accounts/{account}/Messages.json` with `To`,
`From` and `Body`. `Sms::new` takes `base`, which `main.rs` reads from
`ANT_ON_THE_WEB_TWILIO_URL`, set to `https://api.twilio.com` in
`prod.build.cfg`, `beta.build.cfg` and `secrets/dev/build.cfg` next to the
Mailjet settings, so a test runs `Sms` against a local axum server standing in
for Twilio and checks the `To` and `Body` it got. The content, which holds the
code, isn't logged. Twilio's 400 stays
`SmsError::BadPhoneNumber`. It comes last: until the number passes 10DLC
registration Twilio delivers nothing, so only the fake can check it.

### Tests

In `projects/ant-on-the-web/tests/integration/`, named
`{api}_returns_{status_code}_{case}`:

- `two_factor.rs`
  - `users_email_returns_200_sends_code_to_email_verified_twice`
  - `users_email_returns_401_email_never_verified`
  - `users_verification_attempt_returns_200_email_verified_twice`
  - `users_email_returns_200_logs_no_code` and its phone twin
- `password_reset.rs`, its tests renamed to the convention and the username
  dropped
  - `users_password_reset_code_returns_200_sends_email_to_verified_email`
  - `users_password_reset_code_returns_200_sends_nothing_to_unverified_email`
  - `users_password_reset_code_returns_200_sends_nothing_to_unknown_email`
  - `users_password_reset_secret_returns_200_email_code`
  - `users_password_reset_secret_returns_400_email_not_yet_added`
  - `users_password_returns_200_sets_auth_cookie`
  - `users_password_returns_401_secret_used_twice`
  - `users_email_returns_401_password_reset_secret_as_cookie`
- `sms.rs`: `Sms` against the fake Twilio, `twilio_messages_returns_201_...`
  and `..._400_bad_phone_number`.

Codes come from `TestEmailSender::last_otp` and `TestSmsSender::last_otp`,
never from logs. `projects/ant-looking-pretty/tests/e2e/login.spec.ts` gets a
forgot-password case by email and a wrong code through the page, and a login
with two-factor by email, each ending on `/` logged in. The fake ant-on-the-web
in `tests/e2e/site.ts` answers the reset calls and two-factor's, with one code
it accepts and the auth cookie set on success.

## Later

- **Revoking sessions** on a reset needs server-side state for cookies; it's
  part of #3185.
- **Throttling** is per-IP across all of `/api`. Step 1 sends one email or
  text per request to the same contact. A per-contact limit belongs to the
  code-sending functions, for two-factor too.
- **#3107**, codes looked up by contact and not by user and weak cookies
  adding any contact, is fixed separately. Counting verified rows right closes
  it for returning users, not for new ones.
