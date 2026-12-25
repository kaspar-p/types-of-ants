import { StorageNode } from "@/api/archive";
import { ClipboardCopy } from "../ClipboardCopy";
import { formatBytes } from "../bytes";
import { StateBox } from "../StateBox";
import * as styles from "../styles";

/** How full a node is, by what placement counts: shard bytes not yet purged, of its capacity. */
function CapacityBar({ node }: { node: StorageNode }) {
  if (node.capacity_bytes <= 0) {
    return (
      <div className="flex items-center justify-center h-6 w-56 border border-black rounded bg-gray-200 text-xs">
        no capacity, placement skips it
      </div>
    );
  }

  const used = Math.min(1, node.used_bytes / node.capacity_bytes);
  // Like ant-zookeeper-fe's states: fine is green, filling is blue, nearly full is red.
  const fill =
    used >= 0.95 ? "bg-red-700" : used >= 0.8 ? "bg-blue-800" : "bg-green-700";
  return (
    <div className="flex flex-row gap-2 items-center">
      <div className="flex flex-row h-6 w-56 border border-black rounded overflow-hidden bg-gray-100">
        <div className={`${fill} h-full`} style={{ width: `${used * 100}%` }} />
      </div>
      <span className="text-sm whitespace-nowrap">
        {(used * 100).toFixed(1)}% used
      </span>
    </div>
  );
}

export function NodeCard({ node }: { node: StorageNode }) {
  const free = Math.max(0, node.capacity_bytes - node.used_bytes);

  return (
    <div className={`${styles.card} w-fit`}>
      <div className={styles.row}>
        <b>{node.host_id}</b>
        <StateBox state={node.is_active ? "active" : "inactive"} />
        <ClipboardCopy text={node.storage_node_id}>
          <code className="text-sm text-gray-500">{node.storage_node_id}</code>
        </ClipboardCopy>
      </div>

      <CapacityBar node={node} />

      <div className="grid grid-cols-[5rem_auto] gap-x-3 text-sm">
        <span className="text-gray-500">used</span>
        <span>{formatBytes(node.used_bytes)}</span>
        <span className="text-gray-500">free</span>
        <span>{formatBytes(free)}</span>
        <span className="text-gray-500">capacity</span>
        <span>{formatBytes(node.capacity_bytes)}</span>
        <span className="text-gray-500">shards</span>
        <span>{node.placements.toLocaleString()}</span>
        <span className="text-gray-500">protocol</span>
        <code>{node.protocol}</code>
      </div>
    </div>
  );
}

export function StorageNodes({ nodes }: { nodes: StorageNode[] }) {
  const capacity = nodes.reduce((sum, n) => sum + n.capacity_bytes, 0);
  const used = nodes.reduce((sum, n) => sum + n.used_bytes, 0);

  return (
    <section className={styles.section}>
      <div className={styles.heading}>
        <h3 className="m-0">storage nodes</h3>
        <span className="text-sm text-gray-500">
          {nodes.length} nodes, {formatBytes(used)} of {formatBytes(capacity)}{" "}
          used
        </span>
      </div>
      <div className="flex flex-row flex-wrap gap-3">
        {nodes.map((node) => (
          <NodeCard key={node.storage_node_id} node={node} />
        ))}
      </div>
    </section>
  );
}
