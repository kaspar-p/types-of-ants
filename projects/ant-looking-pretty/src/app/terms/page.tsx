import Link from "next/link";
import { TermSection } from "./terms-of-service/page";
import { Strong, Text } from "@/components/Text";

export default function TermsPage() {
  return (
    <div className="h-full flex flex-col items-center justify-center">
      <TermSection>
        <Text>
          <Strong>terms & conditions</Strong>
        </Text>
        <p>
          <Text>
            The following are documents for the privacy policy, terms of
            service, and SMS terms of service for typesofants.org
          </Text>
        </p>
        <ul>
          <li>
            <Text>
              privacy policy:{" "}
              <Link href="/terms/privacy-policy">/terms/privacy-policy</Link>
            </Text>
          </li>
          <li>
            <Text>
              terms of service:{" "}
              <Link href="/terms/terms-of-service">
                /terms/terms-of-service
              </Link>
            </Text>
          </li>
          <li>
            <Text>
              sms terms of service:{" "}
              <Link href="/terms/terms-of-service/sms">
                /terms/terms-of-service/sms
              </Link>
            </Text>
          </li>
        </ul>
      </TermSection>
    </div>
  );
}
