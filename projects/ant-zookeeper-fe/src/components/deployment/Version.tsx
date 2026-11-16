import { splitVersion } from "@/api/zookeeper";
import { ClipboardCopy } from "../ClipboardCopy";

/** A build version with its commit emphasized, copyable. */
export function Version({ version }: { version: string | null }) {
  if (!version) {
    return <code className="text-gray-500">no version</code>;
  }

  const { prefix, commit } = splitVersion(version);

  return (
    <ClipboardCopy text={version}>
      <code className="border rounded-md p-1">
        <span className="text-gray-500">{prefix}</span>
        <b>{commit}</b>
      </code>
    </ClipboardCopy>
  );
}
