# SendGrid data export request

The static site's newsletter box, until it went offline on 2026-02-28, posted to
`kasparpoland.com/api/ant-newsletter` (kaspar-p/personal-website), which added
the address to a SendGrid Marketing Campaigns contact list. The last export of
that list is `projects/ant-using-email/data/emails.csv`, from 2023-12-31. The
account's free trial has ended, so its dashboard and API no longer give the
contacts back.

## Request

- Request number: 30795287
- Submitted: 2026-12-24
- Category: Marketing Campaigns
- Business impact: 3 - P3 General

```txt
I run typesofants.org and we had an API for newsletter signup that created a
Marketing Campaign contact, so I could track. My free trial expired and I would
like to migrate to Twilio SMS and away from email. I would like a one-time
export of my account's data. Per GDPR I think this is a reasonable ask, can this
please be provided? The data export option for Marketing Campaigns seems not to
work. Other sources say that free-trial-expired accounts must upgrade first to
view their contacts or send emails. I just want a full-export of the account's
data.
```

## If they refuse

For the contacts, typesofants.org is the controller and SendGrid the processor.
A processor returns the controller's personal data at the end of its service,
GDPR Article 28(3)(g).
