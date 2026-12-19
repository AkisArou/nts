// The settled-folder walk the hourly sweep's kinds share (count.ts, issue-scratch.ts).
import { lstatSync, readdirSync, type Stats } from "node:fs";

/** An entry the walk cannot read and the sweep cannot make removable; it names the entry. */
export class UnreadableEntry extends Error {
  readonly path: string;
  readonly code: string;
  constructor(path: string, code: string, why: string) {
    super(`${why}: ${path} (${code})`);
    this.name = "UnreadableEntry";
    this.path = path;
    this.code = code;
  }
}

const errno = (error: unknown) => (error as NodeJS.ErrnoException).code;
const closed = (info: Stats) => (info.mode & 0o500) !== 0o500;

/**
 * Nothing under `path` changed after `since` (its own folder's time aside): no
 * run still writes it. Walked by bytes, as removable() walks: a name that is
 * not UTF-8 would name nothing, and a fresh file under it would go unseen.
 * A link is the folder's own entry, never a walk into what it points to: a
 * run's link to a shared corpus or package store is not something it writes.
 *
 * A folder its owner closed (no owner read or search, as a test's mode-000
 * diagnostic is) is walked only when the caller passes `closedFolders`: one
 * this uid owns, whose mode and entries last changed before `since`, is then
 * settled and collected there, and the sweep's removable() walk reopens it.
 * Nothing reaches inside it by name since its mode was removed. Any other
 * entry the walk cannot read throws UnreadableEntry, naming it.
 */
export function settled(path: string, since: number, expectedDevice?: number, closedFolders?: string[]): boolean {
  const slash = Buffer.from("/"), uid = process.getuid?.();
  const walk = (dir: Buffer, info: Stats): boolean => {
    if (closed(info)) {
      if (!closedFolders) throw new UnreadableEntry(dir.toString(), "EACCES", "a folder closed to its owner");
      if (info.uid !== uid) throw new UnreadableEntry(dir.toString(), "EACCES", "a closed folder another user owns");
      if (info.mtimeMs > since || info.ctimeMs > since) return false;
      closedFolders.push(dir.toString());
      return true;
    }
    let names: Buffer[];
    try { names = readdirSync(dir, { encoding: "buffer" }); }
    catch (error) {
      if (expectedDevice === undefined && errno(error) === "ENOENT") return true;
      if (errno(error) === "EACCES" || errno(error) === "EPERM") throw new UnreadableEntry(dir.toString(), errno(error)!, "a folder the walk cannot read");
      throw error;
    }
    for (const name of names) {
      const child = Buffer.concat([dir, slash, name]);
      let entry: Stats;
      try { entry = lstatSync(child); }
      catch (error) {
        if (expectedDevice === undefined && errno(error) === "ENOENT") continue;
        if (errno(error) === "EACCES" || errno(error) === "EPERM") throw new UnreadableEntry(child.toString(), errno(error)!, "an entry the walk cannot read");
        throw error;
      }
      if (expectedDevice !== undefined && entry.dev !== expectedDevice) throw Error('an entry on another device: '+child.toString());
      if (entry.mtimeMs > since || entry.isDirectory() && !walk(child, entry)) return false;
    }
    return true;
  };
  let root: Stats;
  try { root = lstatSync(path); }
  catch (error) { if (expectedDevice === undefined && errno(error) === "ENOENT") return true; throw error; }
  return walk(Buffer.from(path), root);
}
