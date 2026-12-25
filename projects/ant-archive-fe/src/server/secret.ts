import { readFile } from "node:fs/promises";
import path from "node:path";

/**
 * A secret of format `text`, as ant_library's load_secret reads it: `<name>.secret` in
 * TYPESOFANTS_SECRET_DIR, or `<name>` as a Compose file mounts one, trimmed.
 */
export async function loadTextSecret(name: string): Promise<string> {
  const dir = process.env.TYPESOFANTS_SECRET_DIR;
  if (!dir) throw new Error(`reading ${name} needs TYPESOFANTS_SECRET_DIR`);

  for (const file of [`${name}.secret`, name]) {
    try {
      return (await readFile(path.join(dir, file), "utf8")).trim();
    } catch (e) {
      if ((e as NodeJS.ErrnoException).code !== "ENOENT") throw e;
    }
  }
  throw new Error(`no secret ${name} in ${dir}`);
}
