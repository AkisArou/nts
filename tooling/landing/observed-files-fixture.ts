import assert from "node:assert/strict";
import { basename, dirname, resolve } from "node:path";

export const absent = (path: string) => Object.assign(Error("missing observation: " + path), { code: "ENOENT", syscall: "read", path });

type Entry = { ino: number; mode: number; modified: number } & (
  { kind: "file"; text: string } | { kind: "directory" } | { kind: "link"; target: string }
);

export function observedFiles(clock: () => number = () => 0) {
  const entries = new Map<string, Entry>();
  let inode = 0;
  const identify = () => ({ ino: ++inode, mode: 0o755, modified: clock() });
  const get = (path: string) => {
    const entry = entries.get(resolve(path));
    if (!entry) throw absent(path);
    return entry;
  };
  const exists = (path: string) => entries.has(resolve(path));
  const mkdir = (path: string, options: { recursive?: boolean } = {}) => {
    path = resolve(path);
    if (exists(path)) { assert.equal(get(path).kind, "directory", path); return; }
    if (options.recursive) mkdir(dirname(path), options);
    assert.ok(exists(dirname(path)), "create parent of " + path);
    entries.set(path, { ...identify(), kind: "directory" });
  };
  entries.set("/", { ...identify(), kind: "directory" });
  const list = (path: string) => {
    const entry = get(path);
    if (!(entry.mode & 0o400)) throw Object.assign(Error("unreadable directory " + path), { code: "EACCES", syscall: "scandir", path });
    assert.equal(entry.kind, "directory", path);
    return [...entries.keys()].filter(name => name !== path && dirname(name) === path).map(name => basename(name)).sort();
  };
  const read = (path: string) => {
    const entry = get(path);
    assert.equal(entry.kind, "file", path);
    return (entry as Entry & { text: string }).text;
  };
  function readFileSync(path: string): Buffer;
  function readFileSync(path: string, encoding: "utf8"): string;
  function readFileSync(path: string, encoding?: "utf8"): Buffer | string {
    return encoding ? read(path) : Buffer.from(read(path));
  }
  const write = (path: string, text: string | Buffer, replace = false) => {
    path = resolve(path);
    const parent = get(dirname(path));
    assert.equal(parent.kind, "directory", path);
    if (!(parent.mode & 0o200)) throw Object.assign(Error("EACCES: write " + path), { code: "EACCES", path, syscall: "write" });
    const old = entries.get(path);
    entries.set(path, { ...(!replace && old ? old : identify()), kind: "file", text: text.toString() });
  };
  const remove = (path: string, options: { force?: boolean; recursive?: boolean } = {}) => {
    path = resolve(path);
    if (!options.force) get(path);
    if (options.recursive) {
      for (const name of entries.keys()) if (name.startsWith(path + "/")) entries.delete(name);
    } else if ([...entries.keys()].some(name => name.startsWith(path + "/"))) throw Object.assign(Error("directory not empty " + path), { code: "ENOTEMPTY" });
    entries.delete(path);
  };
  const stat = (path: string) => {
    const entry = get(path);
    return { dev: 1, ino: entry.ino, uid: 1000, mtimeMs: entry.modified, size: entry.kind === "file" ? entry.text.length : 0, mode: entry.mode,
      isDirectory: () => entry.kind === "directory", isFile: () => entry.kind === "file", isSymbolicLink: () => entry.kind === "link" };
  };
  return {
    get, existsSync: exists, mkdirSync: mkdir, readdirSync: list, readFileSync, writeFileSync: write, rmSync: remove,
    statSync: stat, lstatSync: stat,
    appendFileSync: (path: string, text: string) => write(path, (exists(path) ? read(path) : "") + text),
    chmodSync: (path: string, mode: number) => { get(path).mode = mode; },
    symlinkSync: (target: string, path: string) => {
      assert.ok(exists(dirname(path)));
      entries.set(resolve(path), { ...identify(), kind: "link", target });
    },
    readlinkSync: (path: string) => {
      const entry = get(path);
      assert.equal(entry.kind, "link", path);
      return (entry as Entry & { target: string }).target;
    },
    under: (path: string) => [...entries.entries()].filter(([name]) => name.startsWith(resolve(path) + "/")),
    record(path: string, value: unknown) { write(path, JSON.stringify(value) + "\n", true); },
  };
}
