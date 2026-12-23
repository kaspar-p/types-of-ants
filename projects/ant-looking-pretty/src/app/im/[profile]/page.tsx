import { Heading, Text } from "@/components/Text";

type ProfilePageProps = {
  readonly params: Promise<{
    readonly profile: string;
  }>;
};

export default async function Profile(props: ProfilePageProps) {
  const { profile } = await props.params;
  return (
    <div>
      <Heading>{profile}</Heading>
      <div>
        <Text>feature coming soon...</Text>
      </div>
    </div>
  );
}
