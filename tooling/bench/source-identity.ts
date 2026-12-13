// A commit's source digest for one binary: the same digest the binary's build
// script embeds from the files on disk (tooling/cli/source_identity.rs, which
// states the format), computed here from the commit's own blobs. Equal digests
// mean the binary was built from exactly that commit's sources under its
// roots (tooling/cli/source-roots.txt), whatever HEAD said at build time.
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { existsSync, lstatSync, readFileSync } from "node:fs";
import { dirname, normalize, posix, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { fileInput } from "../gate/reader-inputs/main.ts";
import { ToolingInstrumentError } from "../gate/step-result.ts";
import {binarySourceRoots,type SourceBinary} from "../gate/source-root-recipe.ts";
import {repositoryInputPath,workingRepositoryEntries,type RepositoryLookup} from "../gate/repository-input-path.ts";

export const SOURCE_ROOTS = fileInput(new URL("../cli/source-roots.txt", import.meta.url));
const ORACLE_RECIPE = fileInput(new URL("../differential/oracle-runtime.ts", import.meta.url));
const SOURCE = fileURLToPath(new URL('../..',import.meta.url));
const ROOTS_PATH=relative(SOURCE,fileURLToPath(SOURCE_ROOTS)).split(sep).join('/');
export type {SourceBinary} from "../gate/source-root-recipe.ts";

/** The roots one binary's digest covers, from the one list both build scripts read; "pinned" names content-pinned reads. */
export function sourceRoots(binary: SourceBinary | "pinned", text = readFileSync(fileURLToPath(SOURCE_ROOTS), "utf8"),
  read: (path:string)=>string = () => readFileSync(fileURLToPath(ORACLE_RECIPE),"utf8")): string[] {
  return binarySourceRoots(binary,text,read);
}

function committedRecipe(root:string,commit:string,env=process.env){
  const read=(path:string)=>execFileSync("git",gitArguments(["show",commit+":"+path]),{cwd:root,env,encoding:"utf8"});
  return {text:read(ROOTS_PATH),read};
}

const sha256 = (bytes: string | Uint8Array) => createHash("sha256").update(bytes).digest("hex");

/** The digest of (path, content) pairs, in byte order of path, as source_identity.rs hashes them. */
export function digestOf(files: readonly { path: string; content: Uint8Array }[]): string {
  const sorted = [...files].sort((a, b) => Buffer.compare(Buffer.from(a.path), Buffer.from(b.path)));
  const digest = createHash("sha256").update("nts-source-v1\n");
  for (const { path, content } of sorted) digest.update(path).update("\0").update(sha256(content)).update("\n");
  return digest.digest("hex");
}

function committedSources(root: string, commit: string, binary: SourceBinary, env = process.env) {
  const {text,read}=committedRecipe(root,commit,env);
  const roots = sourceRoots(binary,text,read);
  const listing = execFileSync("git", gitArguments(["ls-tree", "-r", "-z", "--full-tree", commit, "--", ...roots]), { cwd: root, env, maxBuffer: 1 << 28 }).toString("utf8");
  const entries = listing.split("\0").filter(Boolean).map((line) => {
    const match = /^(\d+) (\w+) ([0-9a-f]+)\t(.*)$/s.exec(line);
    if (!match) throw new ToolingInstrumentError("tooling-setup", `unreadable tree entry at ${commit}: ${line}`);
    return { type: match[2]!, oid: match[3]!, path: match[4]! };
  }).filter((entry) => entry.type === "blob");
  if (!entries.length) throw new ToolingInstrumentError("tooling-setup", `no sources under ${binary}'s roots at ${commit}`);
  return entries;
}

/** Path membership evidence from the current checkout and the nominated commit. */
export function sourcePathDifferences(root: string, commit: string, binary: SourceBinary, env = process.env) {
  const read = (path: string) => readFileSync(resolve(root, path), "utf8");
  const roots = sourceRoots(binary, read(ROOTS_PATH), read);
  const listing = execFileSync("git", gitArguments(["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", ...roots]),
    { cwd: root, env, encoding: "utf8", maxBuffer: 1 << 28 });
  const checkout = new Set(listing.split("\0").filter(path => path && lstatSync(resolve(root, path), { throwIfNoEntry: false })));
  const committed = new Set(committedSources(root, commit, binary, env).map(entry => entry.path));
  return {
    checkoutOnly: [...checkout].filter(path => !committed.has(path)).sort(),
    commitOnly: [...committed].filter(path => !checkout.has(path)).sort(),
  };
}

/** `binary`'s source digest at `commit`, from the commit's blobs under its roots. */
export function sourceDigest(root: string, commit: string, binary: SourceBinary): string {
  const entries = committedSources(root, commit, binary);
  const batch = execFileSync("git", gitArguments(["cat-file", "--batch"]), { cwd: root, input: entries.map((entry) => entry.oid).join("\n") + "\n", maxBuffer: 1 << 30 });
  const files: { path: string; content: Uint8Array }[] = [];
  let at = 0;
  for (const entry of entries) {
    const newline = batch.indexOf(10, at);
    const header = batch.subarray(at, newline).toString("utf8").split(" ");
    if (header[0] !== entry.oid || header[1] !== "blob") throw new ToolingInstrumentError("tooling-setup", `unexpected blob for ${entry.path}: ${header.join(" ")}`);
    const size = Number(header[2]);
    files.push({ path: entry.path, content: batch.subarray(newline + 1, newline + 1 + size) });
    at = newline + 1 + size + 1;
  }
  return digestOf(files);
}

/** The digest a binary names, checked against the measured commit's. */
export function requireSourceDigest(root: string, commit: string, binary: SourceBinary, named: string, what: string): void {
  const expected = sourceDigest(root, commit, binary);
  if (named !== expected)
    throw new ToolingInstrumentError("tooling-setup",
      `${what} was not built from ${commit.slice(0, 12)}'s sources (digest ${named.slice(0, 12)}, expected ${expected.slice(0, 12)}); commit and rebuild with cargo build --release`);
}

const within = (path: string, roots: readonly string[]) => roots.some((root) => path === root || path.startsWith(root + "/"));

function committedEntries(root:string,commit:string,read:(path:string)=>string):RepositoryLookup {
  const listing=execFileSync("git",gitArguments(["ls-tree","-r","-t","-z","--full-tree",commit]),{cwd:root,encoding:"utf8",maxBuffer:1<<28});
  const modes=new Map<string,string>();
  for(const entry of listing.split("\0")){
    if(!entry)continue;
    const tab=entry.indexOf("\t");
    if(tab<0)throw new ToolingInstrumentError("tooling-setup","unreadable tree entry at "+commit);
    modes.set(entry.slice(tab+1),entry.slice(0,6));
  }
  const links=new Map<string,string>();
  return path=>{
    const mode=modes.get(path);
    if(mode===undefined)return undefined;
    if(mode==="120000"){
      if(!links.has(path))links.set(path,read(path));
      return {kind:"link",text:links.get(path)!};
    }
    return {kind:mode==="040000"?"directory":mode==="100644"||mode==="100755"?"file":"other"};
  };
}

/**
 * The repository files a binary's Cargo dep-info names that its digest does
 * not cover. A followed link's own entry and the destination it resolves to
 * must both be covered, including each intermediate link.
 */
export function uncoveredDepInfo(depInfo: string, binary: SourceBinary, text = readFileSync(fileURLToPath(SOURCE_ROOTS), "utf8"),
  read?: (path:string)=>string, revision?:{root:string;entries:RepositoryLookup}): string[] {
  const colon = depInfo.search(/(?<!\\):\s/);
  if (colon < 0) throw new ToolingInstrumentError("tooling-setup", "unreadable dep-info");
  const paths = depInfo.slice(colon + 1).split("\n")[0]!.trim().split(/(?<!\\)\s+/).filter(Boolean).map(path=>path.replaceAll("\\ ", " "));
  const lock = paths.map(path=>normalize(path)).find(path=>revision?path===revision.root+sep+"Cargo.lock":path.endsWith(sep+"Cargo.lock"));
  if (!lock) throw new ToolingInstrumentError("tooling-setup", "dep-info names no Cargo.lock, so its workspace is unknown");
  const workspace = dirname(lock), roots = sourceRoots(binary, text, read), pinned = sourceRoots("pinned", text, read);
  const live=workingRepositoryEntries(workspace),missing=new Set<string>();
  const resolveRead=(path:string,entries:RepositoryLookup)=>repositoryInputPath(path,part=>
    within(part,pinned)?{kind:"directory"}:entries(part));
  for(const absolute of new Set(paths)){
    if(!absolute.startsWith(workspace+sep))continue;
    const path=absolute.slice(workspace.length+1).split(sep).join("/");
    if(path.startsWith("target/")&&posix.normalize(path).startsWith("target/"))continue;
    let resolved:ReturnType<typeof resolveRead>;
    try{
      resolved=resolveRead(path,live);
      if(revision){
        const committed=resolveRead(path,revision.entries);
        if((resolved.links.size||committed.links.size)&&(resolved.path!==committed.path||resolved.kind!==committed.kind||
          JSON.stringify([...resolved.links])!==JSON.stringify([...committed.links])))
          throw Error("link resolution differs from the nominated revision");
        resolved=committed;
      }
      if(resolved.links.size&&resolved.kind!=="file"&&resolved.kind!=="directory")
        throw Error("linked input has no owned target: "+resolved.path);
    }catch(error){
      throw new ToolingInstrumentError("tooling-setup","cannot resolve "+binary+" dep-info input "+path+": "+String(error),{cause:error});
    }
    for(const input of [...resolved.links.keys(),resolved.path])
      if(!within(input,roots)&&!within(input,pinned))missing.add(input);
  }
  return [...missing].sort();
}

/** The build treats a proven uncovered source as a red verdict. */
export class UncoveredBinaryInputs extends ToolingInstrumentError {
  constructor(which:SourceBinary,paths:readonly string[]){
    super("tooling-setup",
      `${which} reads files outside its source roots (tooling/cli/source-roots.txt): ${paths.slice(0, 8).join(", ")}${paths.length > 8 ? ", ..." : ""}`);
  }
}

/** A binary's own dep-info (`<binary>.d` beside it) must name nothing its digest misses. */
export function requireCoveredDepInfo(binary: string, which: SourceBinary, root:string, commit:string): void {
  root=resolve(root);
  const file = binary + ".d";
  if (!existsSync(file)) throw new ToolingInstrumentError("tooling-setup", `${file} is missing: the dep-info Cargo writes beside ${which} says what its digest must cover`);
  const {text,read}=committedRecipe(root,commit);
  const uncovered = uncoveredDepInfo(readFileSync(file, "utf8"), which,text,read,{root,entries:committedEntries(root,commit,read)});
  if (uncovered.length) throw new UncoveredBinaryInputs(which,uncovered);
}
