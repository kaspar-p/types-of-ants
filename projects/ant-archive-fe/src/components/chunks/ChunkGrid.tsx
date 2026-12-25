import { Chunk, StorageNode } from "@/api/archive";
import { ClipboardCopy } from "../ClipboardCopy";
import { Chip } from "../StateBox";
import { formatBytes } from "../bytes";
import * as styles from "../styles";

/** Each shard of `chunk` on `node`: usually none or one. */
function ShardsOn({ chunk, node }: { chunk: Chunk; node: StorageNode }) {
  const here = chunk.shards.flatMap((s) =>
    s.placements
      .filter((p) => p.storage_node_id === node.storage_node_id)
      .map((p) => ({ shard: s, placement: p })),
  );
  if (here.length === 0) return <span className="text-gray-300">·</span>;

  return (
    <span className="flex flex-row gap-1">
      {here.map(({ shard, placement }) => (
        <ClipboardCopy
          key={placement.placement_id}
          text={placement.storage_key}
        >
          <span
            title={`storage key ${placement.storage_key}\nchecksum ${shard.shard_checksum}`}
          >
            <Chip state={node.is_active ? "active" : "inactive"}>
              #{shard.shard_index}
            </Chip>
          </span>
        </ClipboardCopy>
      ))}
    </span>
  );
}

/**
 * One row per chunk, one column per storage node: which shard of each chunk is on which node. A
 * cell copies its shard's storage key.
 */
export function ChunkGrid({
  chunks,
  nodes,
}: {
  chunks: Chunk[];
  nodes: StorageNode[];
}) {
  const columns = {
    gridTemplateColumns: `4rem 5rem 6rem repeat(${nodes.length}, minmax(5rem, auto))`,
  };
  const span = { gridColumn: "1 / -1" };

  return (
    <div className="border rounded-lg w-fit text-sm overflow-x-auto max-w-full">
      <div className={`grid ${styles.table}`} style={columns}>
        <div
          className={`grid grid-cols-subgrid items-end ${styles.tableHeader}`}
          style={span}
        >
          <div>chunk</div>
          <div>size</div>
          <div>state</div>
          {nodes.map((n) => (
            <div key={n.storage_node_id} className="flex flex-col">
              <span>{n.host_id}</span>
              <code className="text-xs font-normal text-gray-500">
                {n.storage_node_id}
              </code>
            </div>
          ))}
        </div>

        {chunks.length === 0 && (
          <i className={`${styles.tableRow} text-gray-500`} style={span}>
            no chunks
          </i>
        )}

        {chunks.map((chunk) => (
          <div
            key={chunk.chunk_id}
            className={`grid grid-cols-subgrid items-center ${styles.tableRow}`}
            style={span}
          >
            <ClipboardCopy text={chunk.chunk_id}>
              <code>{chunk.chunk_index}</code>
            </ClipboardCopy>
            <span>{formatBytes(chunk.chunk_size_bytes)}</span>
            <span className="flex">
              <Chip state={chunk.is_complete ? "complete" : "incomplete"} />
            </span>
            {nodes.map((n) => (
              <ShardsOn key={n.storage_node_id} chunk={chunk} node={n} />
            ))}
          </div>
        ))}
      </div>
    </div>
  );
}
