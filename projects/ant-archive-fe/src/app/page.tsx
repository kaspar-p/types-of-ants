import { listBuckets, listNodes, listObjects } from "@/api/archive";
import { Header } from "@/components/Header";
import { Explorer } from "@/components/objects/Explorer";
import { StorageNodes } from "@/components/storage/NodeCard";
import { notFound } from "next/navigation";
import * as styles from "@/components/styles";

export default async function Home({
  searchParams,
}: {
  searchParams: Promise<{
    bucket?: string;
    prefix?: string;
    next_token?: string;
  }>;
}) {
  const params = await searchParams;
  const [nodes, buckets] = await Promise.all([listNodes(), listBuckets()]);

  const bucket = params.bucket ?? buckets[0]?.bucket_id;
  const prefix = params.prefix ?? "";
  const page = bucket
    ? await listObjects(bucket, prefix, params.next_token)
    : undefined;
  if (bucket && !page) notFound();

  return (
    <div className={styles.page}>
      <Header />

      <StorageNodes nodes={nodes} />

      {bucket && page ? (
        <Explorer
          buckets={buckets}
          bucket={bucket}
          prefix={prefix}
          page={page}
          isFirst={!params.next_token}
        />
      ) : (
        <i className="text-gray-500">no buckets</i>
      )}
    </div>
  );
}
