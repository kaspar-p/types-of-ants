import { getObject, listChunks, listNodes } from "@/api/archive";
import { ClipboardCopy } from "@/components/ClipboardCopy";
import { DateTime } from "@/components/DateTime";
import { Pager } from "@/components/Pager";
import { Header } from "@/components/Header";
import { StateBox } from "@/components/StateBox";
import { formatBytes } from "@/components/bytes";
import { ChunkGrid } from "@/components/chunks/ChunkGrid";
import { explorerHref, folders } from "@/components/objects/href";
import Link from "next/link";
import { notFound } from "next/navigation";
import * as styles from "@/components/styles";

export default async function ObjectPage({
  params,
  searchParams,
}: {
  params: Promise<{ id: string }>;
  searchParams: Promise<{ next_token?: string }>;
}) {
  const { id } = await params;
  const { next_token } = await searchParams;
  const [object, page, nodes] = await Promise.all([
    getObject(id),
    listChunks(id, next_token),
    listNodes(),
  ]);
  if (!object || !page) notFound();

  // Incomplete: uploading, or an upload that failed, which ant-archive-db can't tell apart.
  const state = object.deleted_at
    ? "deleted"
    : object.complete_chunks < object.chunks
      ? "incomplete"
      : "current";
  const parents = folders(object.key);

  return (
    <div className={styles.page}>
      <Header />

      <div className={`${styles.card} w-fit max-w-full`}>
        <h3 className={`${styles.path} m-0`}>
          <Link
            href={explorerHref({ bucket: object.bucket_id })}
            className="text-black"
          >
            <code>{object.bucket_id}</code>
          </Link>
          {parents.map((f) => (
            <span key={f.prefix} className="flex flex-row gap-1 items-center">
              <span className="text-gray-400">/</span>
              <Link
                href={explorerHref({
                  bucket: object.bucket_id,
                  prefix: f.prefix,
                })}
                className="text-black"
              >
                <code>{f.name}</code>
              </Link>
            </span>
          ))}
          <span className="text-gray-400">/</span>
          <b className="wrap-anywhere">{object.key.split("/").at(-1)}</b>
          <ClipboardCopy text={object.id}>
            (<code className="text-sm">{object.id}</code>)
          </ClipboardCopy>
        </h3>

        <div className={styles.row}>
          <StateBox state={state} />
          <code className={styles.value}>{formatBytes(object.size_bytes)}</code>
          <div>
            {object.complete_chunks}/{object.chunks} chunks complete
          </div>
          <div>created</div>
          <DateTime date={object.created_at} />
          {object.deleted_at && (
            <>
              <div>deleted</div>
              <DateTime date={object.deleted_at} />
            </>
          )}
          {state === "current" && (
            <a
              href={`/objects/${encodeURIComponent(object.id)}/download`}
              className={styles.button}
            >
              download
            </a>
          )}
        </div>

        <div className={`${styles.row} text-sm`}>
          <div>strategy</div>
          <code className={styles.value}>{object.chunk_strategy}</code>
          <code className={styles.value}>{object.redundancy_strategy}</code>
          <div>kek</div>
          <ClipboardCopy text={object.kek_id}>
            <code className={styles.value}>
              {object.kek_alias ?? object.kek_id}
            </code>
          </ClipboardCopy>
        </div>

        <Pager
          isFirst={!next_token}
          nextToken={page.nextToken}
          href={(token) =>
            `/objects/${encodeURIComponent(id)}${token ? `?next_token=${encodeURIComponent(token)}` : ""}`
          }
          noun="chunks"
        />
        <ChunkGrid chunks={page.items} nodes={nodes} />
      </div>
    </div>
  );
}
