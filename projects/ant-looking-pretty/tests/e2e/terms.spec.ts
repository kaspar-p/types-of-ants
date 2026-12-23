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
