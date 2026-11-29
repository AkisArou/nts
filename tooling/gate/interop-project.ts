import { globSync, lstatSync, mkdirSync, readdirSync, readFileSync, readlinkSync, rmSync, symlinkSync, unlinkSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { runAsCommand } from "../differential/command-entry/main.ts";
import { copyFixtureDirectory, fixtureWorkspace, linkFixtureInputs } from "../conformance/fixture-workspace.ts";
import { dataDirectory } from "./reader-inputs/main.ts";
import { canonicalLocation, outsideSource } from "./source-containment.ts";

const ROOT = fileURLToPath(new URL("../..", import.meta.url));
const INTEROP = fileURLToPath(dataDirectory(new URL("../../tests/interop/", import.meta.url)));
const SUITE = relative(ROOT, INTEROP);
const SHARED_INPUTS = ["node_modules", "package.json", "runtime", "tooling", "tsconfig.base.json", "tsconfig.fixtures.json"];
// The full suite uses about 150 MB when warm. Leave room for several
// revisions' native inputs before evicting the least recently used entries.
const CACHE_BYTES = 512 * 1024 ** 2;

function copyInterop(root: string, workspace: string): string {
  fixtureWorkspace(root, workspace, SHARED_INPUTS);
  const suite = copyFixtureDirectory(root, workspace, SUITE);
  // Only the installed workspace dependency is carried. The hoisted
  // node_modules directory itself is private to the build.
  linkFixtureInputs(root, workspace, [`${SUITE}/node_modules/@nts/config`]);
  return suite;
}

function directoryOrMissing(path: string): boolean {
  const stat = lstatSync(path, { throwIfNoEntry: false });
  if (stat && !stat.isDirectory()) throw new Error(`interop storage is not a real directory: ${path}`);
  return stat !== undefined;
}

function storage(root: string, target: string): string {
  const actual = canonicalLocation(target);
  // The gate excludes its declared target from the checked source. For a
  // target inside the checkout, accept only its ordinary target/ directory.
  if (actual !== join(canonicalLocation(root), "target")) outsideSource(root, actual, "interop build target");
  mkdirSync(actual, { recursive: true });
  const interop = join(actual, "interop");
  if (!directoryOrMissing(interop)) mkdirSync(interop);
  const store = join(interop, ".gate");
  if (!directoryOrMissing(store)) mkdirSync(store);
  return store;
}

/** Bound the retained files after the compilers have drained. */
export function pruneInteropObjects(cache: string, maxBytes = CACHE_BYTES): void {
  const entries = new Map<string, { paths: string[]; bytes: number; lastUse: number }>();
  let total = 0;
  for (const file of readdirSync(cache, { recursive: true, withFileTypes: true })) {
    if (file.isDirectory()) continue;
    const path = join(file.parentPath, file.name);
    const stat = lstatSync(path);
    const bytes = Math.max(stat.size, stat.blocks * 512);
    const key = path.replace(/\.(o|deps)$/, "");
    const entry = entries.get(key) ?? { paths: [], bytes: 0, lastUse: 0 };
    entry.paths.push(path);
    entry.bytes += bytes;
    // Reads can advance atime on a cache hit. mtime also covers writes on noatime mounts.
    entry.lastUse = Math.max(entry.lastUse, stat.atimeMs, stat.mtimeMs);
    entries.set(key, entry);
    total += bytes;
  }
  if (total <= maxBytes) return;
  for (const entry of [...entries.values()].sort((a, b) => a.lastUse - b.lastUse || a.paths[0]!.localeCompare(b.paths[0]!))) {
    for (const path of entry.paths) unlinkSync(path);
    total -= entry.bytes;
    if (total <= maxBytes) break;
  }
}

/** The step holds the existing interop lock during preparation, use and close. */
export function prepareInterop(root: string, target: string, run: string): void {
  const owner = outsideSource(root, run, "interop run");
  const store = storage(root, target);
  const work = join(store, "work");
  const cache = join(store, "objects");
  const identity = join(store, "source");
  // nts build checks emitted bytes, flags, toolchain and depfile inputs.
  // Stable paths let the same checks decide reuse across compiler revisions.
  const current = canonicalLocation(root) + "\n";
  const previous = lstatSync(identity, { throwIfNoEntry: false });
  if (previous && !previous.isFile()) throw new Error(`interop source identity is not a regular file: ${identity}`);
  const interrupted = directoryOrMissing(work);
  if (interrupted || !previous || readFileSync(identity, "utf8") !== current) {
    // An interrupted compiler might have died between writing an object and
    // publishing its dependency list. Only a completed lease keeps objects.
    rmSync(cache, { recursive: true, force: true });
    writeFileSync(identity, current);
  }
  if (interrupted) rmSync(work, { recursive: true });
  mkdirSync(work);
  writeFileSync(join(work, "owner"), owner);
  mkdirSync(join(work, "build"));
  const suite = copyInterop(root, join(work, "workspace"));
  if (!directoryOrMissing(cache)) mkdirSync(cache);
  for (const config of globSync("**/tsconfig.json", { cwd: suite, exclude: ["**/node_modules/**"] })) {
    const project = dirname(config);
    const objects = join(cache, project);
    mkdirSync(objects, { recursive: true });
    const local = join(suite, project, ".nts");
    if (canonicalLocation(dirname(local)) !== dirname(local))
      throw new Error(`interop project is not a real directory: ${dirname(local)}`);
    if (!directoryOrMissing(local)) mkdirSync(local);
    symlinkSync(objects, join(local, "cache"));
  }
  symlinkSync(work, join(run, "active"));
}

export function finishInterop(root: string, target: string, run: string, successful: boolean): void {
  const owner = outsideSource(root, run, "interop run");
  const store = storage(root, target);
  const link = join(run, "active");
  const work = join(store, "work");
  if (!directoryOrMissing(work) || readlinkSync(link) !== work || readFileSync(join(work, "owner"), "utf8") !== owner)
    throw new Error(`interop run does not own ${work}`);
  const cache = join(store, "objects");
  if (successful) pruneInteropObjects(cache);
  else rmSync(cache, { recursive: true, force: true });
  rmSync(work, { recursive: true });
  unlinkSync(link);
}

runAsCommand(import.meta.url, () => {
  const [command, target, run, argument] = process.argv.slice(2);
  if (target && run) {
    if (command === "prepare" && argument === undefined) return prepareInterop(ROOT, target, run);
    if (command === "finish" && (argument === "ok" || argument === "failed")) return finishInterop(ROOT, target, run, argument === "ok");
  }
  throw new Error("usage: interop-project.ts prepare <target> <run> | finish <target> <run> <ok|failed>");
});
