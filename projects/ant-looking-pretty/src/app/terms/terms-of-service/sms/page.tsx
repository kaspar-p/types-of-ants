import Link from "next/link";
import { TermSection } from "../page";
import { Strong, Text } from "@/components/Text";

export default function SmsTermsOfServicePage() {
  return (
    <div className="h-full flex flex-col items-center justify-center">
      <TermSection>
        <Text>
          <Strong>sms terms of service</Strong>
        </Text>
        <p>
          <Text>last Updated: 2025-08-03</Text>
        </p>
        <p>
          <Text>
            By opting in to receive SMS messages from typesofants.org (“we,”
            “us,” or “our”), you agree to these SMS Terms of Service. These
            terms apply exclusively to SMS/text messaging and are separate from
            our main{" "}
            <Link href="/terms/terms-of-service">Terms of Service</Link>.
          </Text>
        </p>
      </TermSection>
      <TermSection>
        <Text>
          <Strong>what you&apos;re signing up for</Strong>
        </Text>
        <p>
          <Text>
            When you opt in to SMS communications from typesofants.org, you
            consent to receive recurring messages sent via automated technology
            to the mobile number you provided. These messages may include:
          </Text>
        </p>
        <ul>
          <li>
            <Text>Authentication messages for secure sign-in</Text>
          </li>
          <li>
            <Text>Product availability updates</Text>
          </li>
          <li>
            <Text>Order confirmations or delivery notices</Text>
          </li>
          <li>
            <Text>
              Marketing messages about promotions, giveaways, or special
              releases
            </Text>
          </li>
          <li>
            <Text>Operational alerts or customer service follow-ups</Text>
          </li>
        </ul>
        <p>
          <Text>
            Consent to receive these messages is not a condition of purchase.
          </Text>
        </p>
      </TermSection>
      <TermSection>
        <Text>
          <Strong>how to opt in</Strong>
        </Text>
        <p>
          <Text>
            You can opt in to SMS messaging by creating your account and
            choosing the &quot;phone&quot; method of two-factor authentication.
            This is consent for typesofants.org to send SMS messages to the
            phone number provided. Message frequency varies. Standard message
            and data rates may apply. Contact your carrier for details.
          </Text>
        </p>
      </TermSection>
      <TermSection>
        <Text>
          <Strong>how to opt out</Strong>
        </Text>
        <p>
          <Text>
            You may opt out by using any other form of two-factor authentication
            to securely sign in to typesofants.org&apos;s services. For example,
            email-based two-factor authentication is available to all users and
            no further SMS messages would be sent to the mobile number provided.
          </Text>
        </p>
        <p>
          <Text>
            Note that at least one two-factor authentication method must be
            available at all times to use.
          </Text>
        </p>
      </TermSection>
      <TermSection>
        <Text>
          <Strong>changing your number</Strong>
        </Text>
        <p>
          <Text>
            If you change or transfer your mobile number, you agree to
            unsubscribe from our SMS program. This helps ensure new owners of
            your former number are not sent unintended messages.
          </Text>
        </p>
      </TermSection>
      <TermSection>
        <Text>
          <Strong>privacy & data</Strong>
        </Text>
        <p>
          <Text>
            We respect your privacy. Your phone number and any data collected
            through SMS signups will not be sold or shared with third parties
            for marketing purposes. We may share information with service
            providers only to operate our messaging program. For full details,
            please review our{" "}
            <Link href="/terms/privacy-policy">Privacy Policy</Link>.
          </Text>
        </p>
      </TermSection>
      <TermSection>
        <Text>
          <Strong>program availability & limitations</Strong>
        </Text>
        <p>
          <Text>
            SMS services may not be available on all carriers or in all
            locations. Delivery of messages is subject to effective transmission
            by your mobile provider, and we are not responsible for delayed or
            undelivered messages.
          </Text>
        </p>
      </TermSection>
      <TermSection>
        <Text>
          <Strong>changes to this privacy policy</Strong>
        </Text>
        <p>
          <Text>
            We may update this Privacy Policy from time to time, including to
            reflect changes to our practices or for other operational, legal, or
            regulatory reasons. We will post the revised Privacy Policy on this
            website, update the &quot;Last updated&quot; date and provide notice
            as required by applicable law.
          </Text>
        </p>
      </TermSection>
      <TermSection>
        <Text>
          <Strong>contact</Strong>
        </Text>
        <p>
          <Text>
            Should you have any questions about our privacy practices or this
            Privacy Policy, or if you would like to exercise any of the rights
            available to you, please email us at ants@typesofants.org or
            kaspar@typesofants.org.
          </Text>
        </p>
      </TermSection>
    </div>
  );
}
