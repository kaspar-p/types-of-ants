# Profile contacts

Issue #3284. A logged-in user adds and removes emails and phone numbers on
`/profile`. A new one is pending until the code sent to it is entered, and only
then joins the account.

## How it works

### Adding

The profile reuses two-factor's routes, which already put a contact on the
account only after its code:

1. `POST /api/users/email` or `POST /api/users/phone-number` sends a code and
   starts a `verification_attempt` row, valid 5 minutes. With a full cookie and
   a contact not on the account, `code_purpose` picks `CodePurpose::AddContact`,
   whose message says someone asked to add the address to their account. Every
   other code is `TwoFactor`: signing up, or logging in with a contact the
   account has. The profile sends `forceSend: false`, so a contact already on
   the account answers `alreadyAdded` and sends nothing.
2. `POST /api/users/verification-attempt` checks the code and adds the contact
   to `registered_user_email` or `registered_user_phone_number`.

Pending isn't stored apart from the code. `VerificationsDao::pending_contacts`
reads the user's unverified, uncancelled, unexpired attempts for contacts not
on their account, and `GET /api/users/user` returns them as `pendingEmails` and
`pendingPhoneNumbers`. When the code expires the contact stops being pending;
adding it again sends a new one.

### Removing

`POST /api/users/remove-contact` takes `{ method: { email } | { phone } }`,
needs a full cookie, and deletes the row. It refuses a contact not on the
account, and the account's last verified contact: with none,
`authenticate_or_weak_matching_method` lets a weak cookie, which only the
password gives, finish two-factor with any contact.

A removed contact is gone: adding it back sends a new code, and
`password-reset-code` no longer finds the account by it.

### The newsletter

`newsletter_subscription` holds the newsletter's addresses, with no link to
accounts. `POST /api/users/subscribe-newsletter` inserts there and nowhere else,
needs no cookie, and answers 409 for an address already subscribed. An address
on the newsletter can still be added to an account.

Migration 047 made the table, and moved into it every email of the `nobody`
user but `nobody@typesofants.org`, which migration 001 seeded, and every email
on an account with no verified `verification_attempt` for it. It deleted
`nobody`'s seeded email and phone number, so `nobody` holds no contacts and
stays only the author of anonymous suggestions. It dropped
`registered_user_phone_number.deleted_at`, which nothing set or read.

### The profile

`src/app/profile/page.tsx` lists each kind of contact with `ContactList`: each
contact with "remove" while the account has more than one, each pending one with
"enter code", and "add?". `AddContactBox` sends the code and takes it, through
`src/app/login/contactCode.ts`, which `/login/two-factor` shares. A phone number
shows `SmsConsent`, the same terms as two-factor's.

## Problems

- **A stolen cookie can take the account.** The full cookie is valid until
  2033. Holding it, someone can add their own email, then reset the password
  through it. Neither adding nor removing asks for the password or a code to a
  contact the account already has.
- **Codes can go to any address, as often as asked.** Throttling is per IP
  across `/api`. A logged-in user can send codes to anyone's email or phone.
- **A second user can cancel a pending code.** `cancel_outstanding_*` cancels
  by contact, whoever started it, so another user asking for a code to the same
  address cancels the first one's. Whoever reads the inbox still decides who
  finishes.
- **Phone codes don't arrive** until Twilio approves the 10DLC campaign.
