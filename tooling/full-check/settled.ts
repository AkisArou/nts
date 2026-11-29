// The settled-folder walk the hourly sweep's kinds share (count.ts, issue-scratch.ts).
import { lstatSync, readdirSync } from "node:fs";

/**
 * Nothing under `path` changed after `since` (its own folder's time aside): no
 * run still writes it. Walked by bytes, as removable() walks: a name that is
 * not UTF-8 would name nothing, and a fresh file under it would go unseen.
 * A link is the folder's own entry, never a walk into what it points to: a
 * run's link to a shared corpus or package store is not something it writes.
 */
export function settled(path: string, since: number, expectedDevice?: number): boolean {
  const slash = Buffer.from("/");
  const walk = (dir: Buffer): boolean => {
    let names: Buffer[];
    try { names = readdirSync(dir, { encoding: "buffer" }); }
    catch (error) { if (expectedDevice === undefined && (error as NodeJS.ErrnoException).code === "ENOENT") return true; throw error; }
    for (const name of names) {
      const child = Buffer.concat([dir, slash, name]);
      let info;
      try { info = lstatSync(child); }
      catch (error) { if (expectedDevice === undefined && (error as NodeJS.ErrnoException).code === "ENOENT") continue; throw error; }
      if (expectedDevice !== undefined && info.dev !== expectedDevice) throw Error('an entry on another device: '+child.toString());
      if (info.mtimeMs > since || info.isDirectory() && !walk(child)) return false;
    }
    return true;
  };
  return walk(Buffer.from(path));
}
