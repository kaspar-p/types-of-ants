import { Link } from "@/components/Link";
import { Text } from "@/components/Text";

/** What a person agrees to by giving their phone number, shown wherever they type one in. */
export function SmsConsent() {
  return (
    <p className="mt-1">
      <Text>
        by providing your phone number, you agree to receive sms messages from
        typesofants.org for authentication purposes. message and data rates may
        apply. message frequency varies. reply stop to opt out.
        <span className="ml-2 inline-flex gap-2">
          <Link href="/terms/privacy-policy/">privacy policy</Link>
          <Link href="/terms/terms-of-service/sms/">sms terms</Link>
        </span>
      </Text>
    </p>
  );
}
