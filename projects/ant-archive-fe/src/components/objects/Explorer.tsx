import { Bucket, ObjectMetadata, Page } from "@/api/archive";
import Link from "next/link";
import { DateTime } from "../DateTime";
import { Pager } from "../Pager";
import { Chip } from "../StateBox";
import { formatBytes } from "../bytes";
import { explorerHref, folders, keyParts } from "./href";
import * as styles from "../styles";

function BucketTabs({
  buckets,
  selected,
}: {
  buckets: Bucket[];
  selected: string;
}) {
  return (
    <div className={styles.row}>
      {buckets.map((b) => (
        <Link
          key={b.bucket_id}
          href={explorerHref({ bucket: b.bucket_id })}
          className={`flex flex-row gap-2 items-center border rounded-md px-2 py-0.5 text-black no-underline ${
            b.bucket_id === selected
              ? "bg-gray-200 border-black"
              : "hover:bg-gray-100"
          }`}
        >
          <code>{b.bucket_id}</code>
          <Chip state={b.visibility} />
        </Link>
      ))}
    </div>
  );
}

/** Where in the bucket the listing is: the bucket, then each folder of the prefix. */
function Breadcrumb({ bucket, prefix }: { bucket: string; prefix: string }) {
  const trail = folders(prefix + "x");
  return (
    <div className={`${styles.path} text-sm`}>
      <Link href={explorerHref({ bucket })} className="text-black">
        <code>{bucket}</code>
      </Link>
      {trail.map((f) => (
        <span key={f.prefix} className="flex flex-row gap-1 items-center">
          <span className="text-gray-400">/</span>
          <Link
            href={explorerHref({ bucket, prefix: f.prefix })}
            className="text-black"
          >
            <code>{f.name}</code>
          </Link>
        </span>
      ))}
      <span className="text-gray-400">/</span>
    </div>
  );
}

function PrefixForm({ bucket, prefix }: { bucket: string; prefix: string }) {
  return (
    <form action="/" className={`${styles.row} text-sm`}>
      <input type="hidden" name="bucket" value={bucket} />
      <label htmlFor="prefix">prefix</label>
      <input
        id="prefix"
        name="prefix"
        defaultValue={prefix}
        placeholder="key prefix"
        className="border rounded px-1 py-0.5 w-96 font-mono"
      />
      <button type="submit" className={styles.button}>
        list
      </button>
    </form>
  );
}

/** A key, its folders past the listed prefix each a link deeper, its name the link to its chunks. */
function KeyCell({
  object,
  prefix,
}: {
  object: ObjectMetadata;
  prefix: string;
}) {
  const { folders, name } = keyParts(object.key, prefix);
  return (
    <span className="flex flex-row flex-wrap items-center wrap-anywhere">
      {folders.map((f) => (
        <Link
          key={f.prefix}
          href={explorerHref({ bucket: object.bucket_id, prefix: f.prefix })}
          className="text-gray-500 no-underline hover:underline"
        >
          <code>{f.name}/</code>
        </Link>
      ))}
      <Link href={`/objects/${encodeURIComponent(object.id)}`}>
        <code>{name}</code>
      </Link>
    </span>
  );
}

function ChunksCell({ object }: { object: ObjectMetadata }) {
  const complete = object.complete_chunks === object.chunks;
  return (
    <span className="flex flex-row gap-1 items-center">
      <Chip state={complete ? "complete" : "incomplete"}>
        {object.complete_chunks}/{object.chunks}
      </Chip>
    </span>
  );
}

const COLUMNS = "grid-cols-[minmax(16rem,36rem)_6rem_5rem_auto_auto]";

export function Explorer({
  buckets,
  bucket,
  prefix,
  page,
  isFirst,
}: {
  buckets: Bucket[];
  bucket: string;
  prefix: string;
  page: Page<ObjectMetadata>;
  isFirst: boolean;
}) {
  return (
    <section className={styles.section}>
      <div className={styles.heading}>
        <h3 className="m-0">objects</h3>
        <span className="text-sm text-gray-500">
          click one for its chunks and where they are
        </span>
      </div>
      <BucketTabs buckets={buckets} selected={bucket} />

      <div className={`${styles.card} w-fit`}>
        <div className="flex flex-row flex-wrap gap-4 items-center justify-between">
          <Breadcrumb bucket={bucket} prefix={prefix} />
          <PrefixForm bucket={bucket} prefix={prefix} />
        </div>
        <Pager
          isFirst={isFirst}
          nextToken={page.nextToken}
          href={(nextToken) => explorerHref({ bucket, prefix, nextToken })}
          noun="objects"
        />

        <div className="border rounded-lg text-sm">
          <div className={`grid ${COLUMNS} ${styles.table}`}>
            <div
              className={`col-span-5 grid grid-cols-subgrid items-center ${styles.tableHeader}`}
            >
              <div>key</div>
              <div>size</div>
              <div>chunks</div>
              <div>strategy</div>
              <div>created</div>
            </div>

            {page.items.length === 0 && (
              <i className={`col-span-5 ${styles.tableRow} text-gray-500`}>
                no objects{prefix && ` under ${prefix}`}
              </i>
            )}

            {page.items.map((object) => (
              <div
                key={object.id}
                className={`col-span-5 grid grid-cols-subgrid items-center ${styles.tableRow}`}
              >
                <KeyCell object={object} prefix={prefix} />
                <span>{formatBytes(object.size_bytes)}</span>
                <ChunksCell object={object} />
                <code className="text-xs text-gray-600 whitespace-nowrap">
                  {object.chunk_strategy}, {object.redundancy_strategy}
                </code>
                <div className="flex text-xs">
                  <DateTime date={object.created_at} />
                </div>
              </div>
            ))}
          </div>
        </div>
      </div>
    </section>
  );
}
