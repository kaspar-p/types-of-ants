import { getDeployment } from "@/api/zookeeper";
import { ClipboardCopy } from "@/components/ClipboardCopy";
import { DateTime } from "@/components/DateTime";
import { RefreshCounter } from "@/components/RefreshCounter";
import {
  DeploymentTable,
  ProgressBar,
} from "@/components/deployment/DeploymentTable";
import { CancelDeploymentButton } from "@/components/deployment/CancelDeploymentButton";
import { items } from "@/components/deployment/model";
import { StateBox } from "@/components/deployment/StateBox";
import { humanize } from "@/components/deployment/state";
import { Version } from "@/components/deployment/Version";
import Link from "next/link";
import { notFound } from "next/navigation";

export default async function DeploymentPage({
  params,
}: {
  params: Promise<{ id: string }>;
}) {
  const { id } = await params;
  const deployment = await getDeployment(id);
  if (!deployment) notFound();

  const { pipeline } = deployment;

  return (
    <div className="flex flex-col space-y-4 p-2">
      <div className="flex flex-row space-x-4 items-baseline">
        <h1>
          <Link href="/" className="text-black no-underline">
            zoo.typesofants.org
          </Link>
        </h1>
      </div>
      <RefreshCounter />

      <div className="p-3 border rounded-2xl flex flex-col space-y-3">
        <h3 className="flex flex-row space-x-2 items-center">
          <b>{deployment.serviceId}</b>
          <ClipboardCopy text={pipeline.pipelineId}>
            (<code className="text-sm">{pipeline.pipelineId}</code>)
          </ClipboardCopy>
        </h3>

        <div className="flex flex-row flex-wrap gap-2 items-center">
          <StateBox state={pipeline.state} />
          {["building", "active", "failed"].includes(pipeline.state) && (
            <CancelDeploymentButton deploymentId={pipeline.pipelineId} />
          )}
          <Version version={deployment.version} />
          <div>started</div>
          <DateTime date={pipeline.startedAt} />
          {pipeline.finishedAt && (
            <>
              <div>{humanize(pipeline.state)}</div>
              <DateTime date={pipeline.finishedAt} />
            </>
          )}
        </div>

        <div className="flex flex-row flex-wrap gap-2 items-center text-sm">
          <div>revision</div>
          <ClipboardCopy text={pipeline.revisionId}>
            <code>{pipeline.revisionId}</code>
          </ClipboardCopy>
        </div>

        <div className="flex flex-row flex-wrap gap-2 text-sm">
          {deployment.artifacts.map((a) => (
            <ClipboardCopy key={a.architecture} text={a.fingerprint}>
              <code className="border rounded-md p-1">
                {a.architecture} {(a.sizeBytes / 1_000_000).toFixed(1)}MB
              </code>
            </ClipboardCopy>
          ))}
        </div>

        <ProgressBar nodes={items(pipeline).flatMap((i) => i.steps)} />
        <DeploymentTable pipeline={pipeline} />
      </div>
    </div>
  );
}
