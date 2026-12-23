import { expect, test } from "@playwright/test";

/**
 * What Twilio's 10DLC review checks on the SMS terms the two-factor form links: the texts are
 * one-time codes and nothing else, STOP opts out, and HELP says who sends them.
 */
test("the sms terms promise only one-time codes, and say how STOP and HELP work", async ({
  page,
}) => {
  await page.goto("/terms/terms-of-service/sms/");
  const terms = page.locator("body");

  await expect(terms).toContainText("One-time codes to sign in");
  await expect(terms).toContainText("One-time codes to reset your password");
  await expect(terms).not.toContainText(
    /marketing messages|order confirmations|product availability/i,
  );

  await expect(terms).toContainText("Reply STOP to any message to opt out");
  await expect(terms).toContainText("Reply HELP to any message for help");
  await expect(terms).toContainText("kaspar@typesofants.org");
  await expect(terms).not.toContainText("Privacy Policy from time to time");
});

/** Twilio's 10DLC review refuses a privacy policy that lets mobile numbers go to marketers. */
test("the privacy policy never shares or sells mobile numbers or sms consent", async ({
  page,
}) => {
  await page.goto("/terms/privacy-policy/");
  const policy = page.locator("body");
  await expect(policy).toContainText(
    "Mobile numbers, SMS opt-in data and consent, and contact information will not be shared with or sold to third parties, including business and marketing partners.",
  );
  await expect(policy).not.toContainText(/business and marketing partners to/i);
  await expect(policy).not.toContainText(/by email, text message/i);
});
