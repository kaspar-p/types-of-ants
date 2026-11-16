import { Deployment, listDeployments } from "@/api/zookeeper";
import { DateTime } from "@/components/DateTime";
import { RefreshCounter } from "@/components/RefreshCounter";
import { StateBox } from "@/components/deployment/StateBox";
import { Version } from "@/components/deployment/Version";
import Link from "next/link";

function DeploymentLink({ deployment }: { deployment: Deployment }) {
  return (
    <Link
      href={`/deployment/${deployment.deploymentId}`}
      className="flex flex-row flex-wrap gap-2 items-center border rounded-md p-1 text-black no-underline hover:bg-gray-100"
    >
      <StateBox state={deployment.state} />
      <Version version={deployment.version} />
      <div>{deployment.finishedAt ? "deployed" : "started"}</div>
      <DateTime date={deployment.finishedAt ?? deployment.startedAt} />
    </Link>
  );
}

export default async function Home() {
  const { services } = await listDeployments();

  return (
    <div className="flex flex-col space-y-4 p-2">
      <div className="flex flex-row space-x-4 items-baseline">
        <h1>zoo.typesofants.org</h1>
        <Link href="/v-old" className="underline text-sm">
          old pipelines view
        </Link>
      </div>
      <RefreshCounter />

      <div className="border rounded-2xl w-fit">
        <div className="grid grid-cols-[auto_auto_auto] gap-x-4 px-3 py-1">
          <div className="col-span-3 grid grid-cols-subgrid items-center min-h-11">
            <b>service</b>
            <b>latest deployment</b>
            <b>in flight</b>
          </div>

          {services.map((service) => (
            <div
              key={service.serviceId}
              className="col-span-3 grid grid-cols-subgrid items-center min-h-11 py-1 border-t border-gray-200"
            >
              <code>{service.serviceId}</code>

              <div className="flex">
                {service.latestFinished ? (
                  <DeploymentLink deployment={service.latestFinished} />
                ) : (
                  <i className="text-gray-500">never deployed</i>
                )}
              </div>

              <div className="flex flex-col gap-1">
                {service.active.map((deployment) => (
                  <DeploymentLink
                    key={deployment.deploymentId}
                    deployment={deployment}
                  />
                ))}
              </div>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
