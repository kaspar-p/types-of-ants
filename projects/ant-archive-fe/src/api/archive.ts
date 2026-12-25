import { resolve } from "@/server/discovery";
import { loadTextSecret } from "@/server/secret";

// Types mirror ant-archive-client's buckets.rs and metadata.rs, what ant-archive sends.

export type Visibility = "public" | "internal" | "private";

export type Bucket = {
  bucket_id: string;
  visibility: Visibility;
};

export type ObjectMetadata = {
  id: string;
  key: string;
  created_at: string;
  bucket_id: string;
  /** Its chunks' bytes, before redundancy. */
  size_bytes: number;
  chunks: number;
  /** Fewer than `chunks` while it's uploading, or if its upload failed. */
  complete_chunks: number;
  chunk_strategy: string;
  redundancy_strategy: string;
  kek_id: string;
  kek_alias: string | null;
  /** When its key was deleted or overwritten. */
  deleted_at: string | null;
};

export type StorageNode = {
  storage_node_id: string;
  host_id: string;
  protocol: string;
  is_active: boolean;
  created_at: string;
  deactivated_at: string | null;
  /** What ant-archive may place on it. */
  capacity_bytes: number;
  /** Shard bytes placed on it that the vacuum hasn't purged, as placement counts them. */
  used_bytes: number;
  placements: number;
};

export type Placement = {
  placement_id: string;
  storage_node_id: string;
  host_id: string;
  storage_key: string;
  created_at: string;
};

export type Shard = {
  shard_id: string;
  shard_index: number;
  shard_size_bytes: number;
  shard_checksum: string;
  placements: Placement[];
};

export type Chunk = {
  chunk_id: string;
  chunk_index: number;
  chunk_size_bytes: number;
  is_complete: boolean;
  created_at: string;
  shards: Shard[];
};

/** A page of a listing, and the next page's token if there's one. */
export type Page<T> = {
  items: T[];
  nextToken: string | null;
};

/** ant-archive-client's pages.rs. */
const NEXT_TOKEN_HEADER = "x-ant-next-token";

async function baseUrl(): Promise<string> {
  const endpoint = await resolve("ant-archive");
  if (!endpoint) throw new Error("no ant-archive in service discovery");
  return `http://${endpoint.address}:${endpoint.port}`;
}

/** `segments`, percent-encoded one by one, as ant-archive's routes take them. */
function path(...segments: string[]): string {
  return "/" + segments.map(encodeURIComponent).join("/");
}

async function request(route: string): Promise<Response | undefined> {
  const token = await loadTextSecret("ant_archive_fe_token");
  // no-store: the page must always show the current state, never a cached one.
  const res = await fetch(`${await baseUrl()}${route}`, {
    cache: "no-store",
    headers: { Authorization: `Bearer ${token}` },
  });
  if (res.status === 404) return undefined;
  if (!res.ok) {
    throw new Error(
      `GET ${route} failed with ${res.status}: ${await res.text()}`,
    );
  }
  return res;
}

/** One page of a listing, the first without `nextToken`. */
async function page<T>(
  route: string,
  field: string,
  nextToken: string | undefined,
): Promise<Page<T> | undefined> {
  const res = await request(
    `${route}?next_token=${encodeURIComponent(nextToken ?? "")}`,
  );
  if (!res) return undefined;
  const body = await res.json();
  return { items: body[field], nextToken: res.headers.get(NEXT_TOKEN_HEADER) };
}

/** Every page of a listing. */
async function everything<T>(route: string, field: string): Promise<T[]> {
  const items: T[] = [];
  let nextToken: string | undefined = undefined;
  do {
    const next: Page<T> | undefined = await page<T>(route, field, nextToken);
    if (!next) throw new Error(`GET ${route} returned 404`);
    items.push(...next.items);
    nextToken = next.nextToken ?? undefined;
  } while (nextToken);
  return items;
}

export async function listNodes(): Promise<StorageNode[]> {
  return everything("/m/nodes", "nodes");
}

export async function listBuckets(): Promise<Bucket[]> {
  return everything("/buckets", "buckets");
}

export async function listObjects(
  bucketId: string,
  prefix: string,
  nextToken: string | undefined,
): Promise<Page<ObjectMetadata> | undefined> {
  const route = prefix
    ? path("m", "objects", bucketId, ...prefix.split("/"))
    : path("m", "objects", bucketId);
  return page(route, "objects", nextToken);
}

export async function getObject(
  objectId: string,
): Promise<ObjectMetadata | undefined> {
  const res = await request(path("m", "object", objectId));
  return res?.json();
}

export async function listChunks(
  objectId: string,
  nextToken: string | undefined,
): Promise<Page<Chunk> | undefined> {
  return page(path("m", "chunks", objectId), "chunks", nextToken);
}

/** The bytes of the key's current object, from ant-archive's regular GET, as they stream. */
export async function getObjectBytes(
  bucketId: string,
  key: string,
): Promise<Response | undefined> {
  return request(path("o", bucketId, ...key.split("/")));
}
