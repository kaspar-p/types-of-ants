import { TwoFactorMethod, TwoFactorVerificationBox } from "../two-factor";
import { Title } from "@/components/Text";

type TwoFactorPageProps = {
  readonly searchParams: Promise<{
    readonly choice?: string | string[];
  }>;
};

export default async function TwoFactorPage(props: TwoFactorPageProps) {
  // ?choice=phone links straight to the phone method, its SMS disclosure shown as the page is
  // served, for Twilio's 10DLC reviewers.
  const { choice } = await props.searchParams;
  const method: TwoFactorMethod = choice === "phone" ? "phone" : "email";
  return (
    <div className="h-full w-full flex flex-col md:flex-row justify-center">
      <>
        <div className="m-4 w-full md:w-8/12 xl:w-3/12">
          <Title>two-factor</Title>
          <TwoFactorVerificationBox method={method} />
        </div>
      </>
    </div>
  );
}
