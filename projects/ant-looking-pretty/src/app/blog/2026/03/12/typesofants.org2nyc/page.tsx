import { BlogPage } from "@/app/blog/BlogPage";
import { Strong, Text } from "@/components/Text";

export default function NycMoveBlog() {
  return (
    <BlogPage
      title="typesofants.org moves to nyc"
      href="/blog/2026/03/12/typesofants.org2nyc"
      formattedDate={"Feb 28 2026 - Mar 12 2026"}
    >
      <div>
        <Text>
          this is an event log kept daily during typesofants.org&apos;s move
          from toronto, ontario, to nyc.
        </Text>
      </div>

      <div className="mb-1">
        <Text>
          <Strong>what happened?</Strong>
        </Text>
      </div>

      <div className="flex flex-col space-y-1">
        <div className="pl-3">
          <Text>
            <Strong>2026-02-28</Strong>: typesofants.org was taken offline
          </Text>
        </div>

        <div className="pl-3">
          <Text>
            <Strong>2026-03-01</Strong>: typesofants.org started the move in
            fort collins, colorado
          </Text>
        </div>

        <div className="pl-3">
          <Text>
            <Strong>2026-03-02</Strong>: typesofants.org made it to omaha,
            nebraska wayy too late
          </Text>
        </div>

        <div className="pl-3">
          <Text>
            <Strong>2026-03-03</Strong>: typesofants.org experienced the busiest
            culver&apos;s in america in iowa city, iowa
          </Text>
        </div>

        <div className="pl-3">
          <Text>
            <Strong>2026-03-03</Strong>: typesofants.org spent the night in
            kalamazoo, michigan
          </Text>
        </div>

        <div className="pl-3">
          <Text>
            <Strong>2026-03-04</Strong>: typesofants.org made it safely to
            toronto, ontario
          </Text>
        </div>

        <div className="pl-3">
          <Text>
            <Strong>2026-03-05</Strong>: typesofants.org spent the day packing
            and stressing about how much stuff it owns in toronto, ontario
          </Text>
        </div>

        <div className="pl-3">
          <Text>
            <Strong>2026-03-06</Strong>: typesofants.org experienced the
            windiest, hilliest, foggiest roads to spend the night in lincoln
            park, new jersey
          </Text>
        </div>

        <div className="pl-3">
          <Text>
            <Strong>2026-03-07</Strong>: typesofants.org enlisted someone&apos;s
            help and moved everything into its new home in brooklyn, ny! it
            slept dog-tired
          </Text>
        </div>

        <div className="pl-3">
          <Text>
            <Strong>2026-03-08</Strong>: typesofants.org explored and shopped
            for its first new groceries, furniture, and built its eventual home
            desk
          </Text>
        </div>

        <div className="pl-3">
          <Text>
            <Strong>2026-03-09</Strong>: typesofants.org had sushi on the floor
          </Text>
        </div>

        <div className="pl-3">
          <Text>
            <Strong>2026-03-10</Strong>: typesofants.org plugged in all (8)
            servers, (2) network switches, (4) power blocks, (1) extension cord,
            (16) nails and a complete lack of cable organization. still no
            internet
          </Text>
        </div>

        <div className="pl-3">
          <Text>
            <Strong>2026-03-12</Strong>: typesofants.org finally got internet
            installed and came online in the form of 3 servers plugged together
            on the floor, after a bit of fighting with verizon
          </Text>
        </div>
      </div>
    </BlogPage>
  );
}
