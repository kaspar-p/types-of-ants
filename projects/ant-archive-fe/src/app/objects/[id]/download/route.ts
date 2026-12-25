import { getObject, getObjectBytes } from "@/api/archive";

/**
 * The object's bytes as a download, through ant-archive's regular GET of its key. That GET serves
 * the key's current object, so a deleted or overwritten object has none to download.
 */
export async function GET(
  _request: Request,
  { params }: { params: Promise<{ id: string }> },
): Promise<Response> {
  const { id } = await params;
  const object = await getObject(id);
  if (!object || object.deleted_at) {
    return new Response(null, { status: 404 });
  }

  const bytes = await getObjectBytes(object.bucket_id, object.key);
  if (!bytes) return new Response(null, { status: 404 });

  const name = object.key.split("/").at(-1) ?? object.key;
  return new Response(bytes.body, {
    headers: {
      "Content-Type": "application/octet-stream",
      "Content-Disposition": `attachment; filename*=UTF-8''${encodeURIComponent(name)}`,
    },
  });
}
