# RCS business messaging answers

Twilio's RCS sender registration, so texts show the typesofants.org name and
logo instead of a phone number. Apple Messages for Business was not used: it
only lets the customer start a conversation, and the site texts first.

Registered for Canada only, on 2026-12-31. The US costs a $500 one-time fee and
$100 a year for brand verification.

## Brand

- Logo:
  https://www.typesofants.org/assets/brand/2026-12-31-ant-logo.jpeg
- Banner:
  https://www.typesofants.org/assets/brand/2026-12-31-title-banner.png
- Accent color: `#1447E6`, the site's info color, Tailwind `blue-700`. Gold
  (`#FFD700`) is too light against white.

## What will you use RCS messaging for?

RCS messaging is to provide a better one-time password experience for
end-users. These messages appear when a user explicitly chooses to use phone
two-factor authentication (selecting "phone" during sign-up, see:
https://www.typesofants.org/login/two-factor/?choice=phone) and then viewing the
terms there. The sender being branded with typesofants.org builds brand trust in
that the otp is not coming from a random number, but from a label/logo/brand
they recognize ("typesofants.org").

This two-factor choice gets exercised on login (all accounts are mandatory
two-factor authenticated), on forgot-password flows, and when the user
explicitly adds a phone number to their logged-in account. The user always has
the choice to use email two-factor instead of phone.

## What action triggers a message to be sent to the customer?

A message is only sent on the user's action: forgot-password flows, initial
signup, login, or adding a phone number to their account. The user always has
the choice to use email two-factor rather than texts. The user can also opt to
resend an existing request for a code.

If the user texts first with a text containing "ant", that is interpreted as an
"ant suggestion" (the primary way users contribute ants to the website). This is
a receive path, and typesofants.org will then send an acknowledgement that their
ant was received.

If the received message was the first message from that phone number,
typesofants.org also sends a welcome message, explaining the terms and the above
"ant suggestion" mechanism. We never send promotional messages.

## Describe how customers opt-in to receive messages

Signup: The user chooses "phone" (or navigates,
https://www.typesofants.org/login/two-factor/?choice=phone) during sign-up.
They could have chosen email (opt-in).

Login: After a signup when the user has chosen "phone" (opt-in), each login
attempt sends a two-factor one-time-code to the verified phone number.

Forgot-password: For an account that performed signup with a registered phone
number (opt-in), attempting password recovery on the account sends a one-time
code to that phone number.

Adding a phone: Users that are already logged in can add a new phone number to
their account, in doing so are opting-in to receiving text messages. Adding a
new number sends a one-time-code to ensure that the user has control over that
phone number to associate it with their account.

Resending a code: For the above methods, a "resend code" button asks the user
to retry transmission (opt-in).

All other messages are RESPONSES to typesofants.org receiving texts at the
number.

## Opt-in method URLs

https://www.typesofants.org/login/two-factor/?choice=phone

## Opt-out message

typesofants.org: You have successfully been unsubscribed. You will not receive
any more messages from this number. Reply START to resubscribe.

## Status callback URL

https://www.typesofants.org/api/webhooks/twilio

## How reviewers test the opt-in flow

- Navigate to https://www.typesofants.org/login
- On the right-side of the screen there is a signup form. Enter a username and
  password (password must contain the word "ant" somewhere) to create a user.
  Repeat the password. Click submit.
  - I recommend the username "{self}-carriertest" to ensure no username
    conflicts, but anything works.
- This brings you to https://www.typesofants.org/login/two-factor/.
- On that page, click the dropdown to select "phone", and read the terms of
  service.
- Enter a valid phone number here. Press submit.
- You will receive a text like "[typesofants.org] your one-time code is:
  ant-zawcr". Enter the code ("ant-zawcr") into the box, and login.

You can text that number STOP to opt-out at any time.
