/** The explorer's URL: a bucket, a key prefix in it, and a page of its objects. */
export function explorerHref({
  bucket,
  prefix,
  nextToken,
}: {
  bucket: string;
  prefix?: string;
  nextToken?: string;
}): string {
  const params = new URLSearchParams({ bucket });
  if (prefix) params.set("prefix", prefix);
  if (nextToken) params.set("next_token", nextToken);
  return `/?${params}`;
}

/** The prefix of each folder in `key`, like "a/" and "a/b/" for "a/b/c". */
export function folders(key: string): { name: string; prefix: string }[] {
  const parts = key.split("/").slice(0, -1);
  return parts.map((name, i) => ({
    name,
    prefix: parts.slice(0, i + 1).join("/") + "/",
  }));
}

/**
 * A listed key's folders and name, past the prefix's last folder: a prefix can end partway into a
 * name, like "note" for "notes/note-001.txt", which still shows the folder "notes" whole. Each
 * folder's prefix is from the bucket's root.
 */
export function keyParts(
  key: string,
  prefix: string,
): { folders: { name: string; prefix: string }[]; name: string } {
  const listed = prefix.slice(0, prefix.lastIndexOf("/") + 1);
  const rest = key.slice(listed.length);
  return {
    folders: folders(rest).map((f) => ({
      name: f.name,
      prefix: listed + f.prefix,
    })),
    name: rest.split("/").at(-1) ?? rest,
  };
}
