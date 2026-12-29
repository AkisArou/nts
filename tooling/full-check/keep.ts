// The one table of what nts tools keep under ~/.cache (keep.json): why each
// folder is kept, or the age at which cleanup.ts removes what is inside it.
import {readFileSync,readdirSync,lstatSync} from 'node:fs';
import {join,isAbsolute} from 'node:path';
import {fileURLToPath} from 'node:url';
import {poolAt,poolFolders} from '../gate/pool-folders.ts';
export type FolderStat = (path:string)=>{isDirectory():boolean;isSymbolicLink():boolean;mtimeMs:number};
export type TargetLock={path:string;owner:string};
export type TargetDeclaration=string|{tree:string;lock:TargetLock};
/** Each folder directly inside an aged root is one unit: it goes whole, or stays. */
export type AgedRoot={kind:'aged';days:number;why:string;writer?:string;
  /** Only the folders whose name matches; every folder without it. */
  match?:string;
  /** What a unit's name is checked against: the issues whose numbers are in it, or the full check's state, main and verified. */
  names?:'issue'|'full-check';
  /** In an issue's folder: the subfolder whose files a build makes again. Once the issue is closed it goes this many days after its last change. */
  output?:{folder:string;days:number};
  /** Reading a file inside counts as a change, for a cache whose hits write nothing. */
  reads?:true;
  /** Folders that never go, and why. */
  except?:Record<string,string>};
export type Keep = (
  | { kind: "kept" | "folders"; why: string; writer?: string }
  | { kind: "pool"; why: string }
  | AgedRoot
) & { targets?: Record<string, TargetDeclaration>; targetScratch?: Record<string,string>; legacyTargetScratch?: string[] };

export const KEEP_FILE = fileURLToPath(new URL("keep.json", import.meta.url));

/** Keyed by the path under ~/.cache; "." is ~/.cache itself. A `folders`
 * row says that each folder inside it has a row of its own. */
export function readKeep(file = KEEP_FILE): Record<string, Keep> {
  const value = JSON.parse(readFileSync(file, "utf8")) as Record<string, Keep>;
  const inside = (path: string) => path !== "" && !isAbsolute(path) && path.split("/").every(part => part !== "" && part !== "." && part !== "..");
  for (const [name, keep] of Object.entries(value)) {
    const bad = (why: string): never => { throw new Error(`${file}: ${name} ${why}`); };
    if (!inside(name) && !(name === "." && keep.kind === "aged" && keep.match)) bad("is not a path inside ~/.cache");
    if (!["kept", "folders", "pool", "aged"].includes(keep.kind)) bad(`has an unknown kind ${String(keep.kind)}`);
    if (typeof keep.why !== "string" || !keep.why) bad("does not say why");
    if (keep.kind === "aged") {
      if (!Number.isSafeInteger(keep.days) || keep.days < 1) bad("has no whole number of days");
      if (keep.names !== undefined && keep.names !== "issue" && keep.names !== "full-check") bad(`checks names against an unknown source ${String(keep.names)}`);
      if (keep.match !== undefined) new RegExp(keep.match);
      if (keep.output !== undefined && (keep.names !== "issue" || !/^\w+$/.test(keep.output.folder) || !(keep.output.days > 0))) bad("has an output that is not one folder of an issue's with its days");
      if (keep.reads !== undefined && keep.reads !== true) bad(`has reads ${String(keep.reads)}; it is true or absent`);
    }
    if (keep.targetScratch !== undefined || keep.legacyTargetScratch !== undefined) {
      if (keep.kind !== "pool") bad("declares target scratch; only the pool does");
      const names = [...Object.keys(keep.targetScratch ?? {}), ...keep.legacyTargetScratch ?? []];
      if (names.some(child => typeof child !== "string" || !inside(child) || child.includes("/")) ||
        Object.values(keep.targetScratch ?? {}).some(writer => typeof writer !== "string" || !writer)) bad("has an invalid target scratch declaration");
    }
    if (keep.targets === undefined) continue;
    if (keep.kind === "pool") bad("is a pool, whose kind declares each slot's target");
    for (const [target, declaration] of Object.entries(keep.targets)) {
      const tree = typeof declaration === "string" ? declaration : declaration?.tree;
      if (typeof declaration !== "string" && (!inside(declaration?.lock?.path ?? "") || declaration.lock.owner !== "tooling/conformance/pin-lock.ts")) bad(`${target} has an unknown target lock owner or path`);
      if (!inside(target) || typeof tree !== "string" || !inside(tree)) bad(`declares target ${target} of tree ${String(tree)}; both must be relative paths inside its folder`);
    }
  }
  return value;
}
function targetSlots(dir:string,stat:FolderStat=lstatSync):{name:string;path:string}[]{
  let names:string[];
  try{names=readdirSync(dir);}catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return [];throw error;}
  return names.sort().flatMap(name=>{
    const path=join(dir,name);
    try{const info=stat(path);return info.isDirectory()||info.isSymbolicLink()?[{name,path}]:[];}
    catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return [];throw error;}
  });
}
/** A declared cargo target and the tree whose builds write it. */
export type DeclaredTarget = { target: string; tree: string; lock?:TargetLock };
/** Every cargo target keep.json declares under `cache`, pool slots' included, whether or not it exists. */
export function declaredTargets(cache: string, keep: Record<string, Keep>, stat?: FolderStat): DeclaredTarget[] {
  return Object.entries(keep).flatMap(([name, rule]) => rule.kind === "pool"
    ? poolFolders(poolAt(join(cache, name))).flatMap(folder => targetSlots(folder, stat)).filter(slot => /^\d+$/.test(slot.name)).map(slot => ({ target: join(slot.path, "target"), tree: slot.path }))
    : Object.entries(rule.targets ?? {}).map(([target, declaration]) => {
      const tree=typeof declaration==='string'?declaration:declaration.tree;
      return {target:join(cache,name,target),tree:join(cache,name,tree),...(typeof declaration==='string'?{}:{lock:{owner:declaration.lock.owner,path:join(cache,name,declaration.lock.path)}})};
    }));
}

/** Explicit writer-owned namespaces. Legacy names are a bounded migration,
 * removed once no pool tree carries the old layout and no legacy trash remains. */
export function targetScratch(keep:Record<string,Keep>=readKeep()):{names:Record<string,string>;legacy:readonly string[]}{
  const pools=Object.values(keep).filter(rule=>rule.kind==='pool');
  return {names:Object.assign({},...pools.map(rule=>rule.targetScratch??{})) as Record<string,string>,legacy:pools.flatMap(rule=>rule.legacyTargetScratch??[])};
}
