import { Deployment, listDeployments } from "@/api/zookeeper";
import { DateTime } from "@/components/DateTime";
import { RefreshCounter } from "@/components/RefreshCounter";
import { byRecentDeploy } from "@/components/deployment/model";
import { StateBox } from "@/components/deployment/StateBox";
import { deployAgeColor } from "@/components/deployment/state";
import { Version } from "@/components/deployment/Version";
import Link from "next/link";

/** State and version, then when it deployed or started underneath, so every card has one shape. */
function DeploymentLink({ deployment, now }: { deployment: Deployment; now: number }) {
  const deployed = deployment.state === "finished" && deployment.finishedAt;

  return (
    <Link
      href={`/deployment/${deployment.deploymentId}`}
      className="flex flex-col gap-1 border rounded-md p-1 text-black no-underline hover:bg-gray-100"
    >
      <div className="flex flex-row gap-2 items-center">
        <StateBox
          state={deployment.state}
          color={deployed ? deployAgeColor(now - new Date(deployed).getTime()) : undefined}
        />
        <Version version={deployment.version} />
      </div>
      <div className="flex flex-row gap-1 items-center text-sm">
        <div>{deployed ? "deployed" : "started"}</div>
        <DateTime date={deployed || deployment.startedAt} />
      </div>
    </Link>
  );
}

export default async function Home() {
  // The RefreshCounter reads them again every 10 seconds, so readAt stays close to now.
  const { services, readAt: now } = await listDeployments();

  return (
    <div className="flex flex-col space-y-4 p-2">
      <h1>zoo.typesofants.org</h1>
      <RefreshCounter />

      <div className="border rounded-2xl w-fit">
        <div className="grid grid-cols-[auto_auto_auto_auto] gap-x-4 px-3 py-1">
          <div className="col-span-4 grid grid-cols-subgrid items-center min-h-11">
            <b>service</b>
            <b>last deployed</b>
            <b>last attempt</b>
            <b>this attempt</b>
          </div>

          {byRecentDeploy(services).map((service) => (
            <div
              key={service.serviceId}
              className="col-span-4 grid grid-cols-subgrid items-center min-h-11 py-1 border-t border-gray-200"
            >
              <code>{service.serviceId}</code>

              <div className="flex">
                {service.latestFinished ? (
                  <DeploymentLink deployment={service.latestFinished} now={now} />
                ) : (
                  <i className="text-gray-500">never deployed</i>
                )}
              </div>

              <div className="flex">
                {service.lastAttempt && (
                  <DeploymentLink deployment={service.lastAttempt} now={now} />
                )}
              </div>

              <div className="flex flex-col gap-1">
                {service.active.map((deployment) => (
                  <DeploymentLink
                    key={deployment.deploymentId}
                    deployment={deployment}
                    now={now}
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
