// Test infrastructure only: where a test keeps its scratch. A test gets a
// fresh folder and the folder goes when the test ends; no test picks a
// ~/.cache root of its own (docs/plan.md, Tooling: every tool's scratch lives
// under the run's TMPDIR).
//
// The folder is under TMPDIR when that is on the cache disk, as the gate's
// canonical environment makes it: inside the run, so what a stopped run leaves
// goes with the run. A test run by hand without one uses ~/.cache/nts/tests,
// never /tmp's tmpfs (AGENTS.md, The machine), and the hourly count names
// what a stopped test left there.
import { lstatSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync } from "node:fs";
import { homedir } from "node:os";
import { basename, isAbsolute, join, relative, resolve } from "node:path";
import {hostObservations} from './host-observations.ts';
import {removable} from './removable-tree.ts';

export type TestScratchReceipt={path:string;dev:string;ino:string;uid:string;createdAt:number;empty:true};
/** The creator witnesses emptiness before handing the namespace to any test. */
export function createTestScratchRoot(parent:string,prefix:string){
  const startedAt=hostObservations().wallNow();mkdirSync(parent,{recursive:true});
  const path=realpathSync(mkdtempSync(join(parent,prefix))),info=lstatSync(path,{bigint:true});
  if(!info.isDirectory()||info.isSymbolicLink()||readdirSync(path).length)throw Error('test scratch root was not created empty: '+path);
  const receipt:TestScratchReceipt={path,dev:String(info.dev),ino:String(info.ino),uid:String(info.uid),createdAt:hostObservations().wallNow(),empty:true};
  return {path,startedAt,receipt};
}
export function verifyTestScratchRoot(receipt:TestScratchReceipt):void{
  const info=lstatSync(receipt.path,{bigint:true});
  if(!info.isDirectory()||info.isSymbolicLink()||String(info.dev)!==receipt.dev||String(info.ino)!==receipt.ino||String(info.uid)!==receipt.uid||realpathSync(receipt.path)!==receipt.path)
    throw Error('test scratch root was replaced: '+receipt.path);
}

export const TEST_SCRATCH_ROOT = join(homedir(), ".cache/nts/tests");

/** The folder tests' scratch goes under: TMPDIR when it is inside ~/.cache, else TEST_SCRATCH_ROOT. */
export function testScratchBase(env: NodeJS.ProcessEnv = process.env): string {
  const tmp = env.TMPDIR ? resolve(env.TMPDIR) : null;
  const under = tmp === null ? null : relative(join(homedir(), ".cache"), tmp);
  return under && !under.startsWith("..") && !isAbsolute(under) ? tmp! : TEST_SCRATCH_ROOT;
}

/** A fresh folder `<name>-XXXXXX` for one test; the caller removes it. */
export function newTestScratch(name: string): string {
  const base = testScratchBase();
  mkdirSync(base, { recursive: true });
  return mkdtempSync(join(base, `${name}-`));
}

/**
 * Remove a test's scratch folder, whatever the test left in it: a test that
 * removes a folder's modes (a mode-000 diagnostic, a read-only input) may
 * fail before it restores them, and node:test runs after hooks in the order
 * they were added, so this removal, added first, runs before any later one.
 * The folder's own walk restores them on every path (removable-tree.ts).
 */
export function removeTestScratch(dir: string): void {
  try { lstatSync(dir); }
  catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return; throw error; }
  removable(dir);
  rmSync(dir, { recursive: true, force: true });
}

/** A fresh folder `<name>-XXXXXX`, removed when test `t` ends. */
export function testScratch(t: { after(fn: () => void): void }, name: string): string {
  const dir = newTestScratch(name);
  t.after(() => removeTestScratch(dir));
  return dir;
}

// A test binary owns its namespace. Its guard normally empties it; the parent
// reports and removes anything a panic, abort or killed child left behind.



export class TestScratch {
  readonly path:string;
  readonly receipt:TestScratchReceipt;
  readonly startedAt:number;
  constructor(parent:string,binary:string) {
    const root=createTestScratchRoot(parent,`${basename(binary).replace(/[^a-zA-Z0-9_-]/g,'_')}-`);
    this.path=root.path;this.receipt=root.receipt;this.startedAt=root.startedAt;
  }
  environment(env:NodeJS.ProcessEnv):NodeJS.ProcessEnv {
    return {...env,NTS_TEST_SCRATCH_ROOT:this.path};
  }
  finish():string[] {
    verifyTestScratchRoot(this.receipt);
    try {
      return readdirSync(this.path).sort().map(name=>join(this.path,name));
    } finally {
      removeTestScratch(this.path);
    }
  }
}

/** Direct compile-time scratch would bypass the runner's private namespace. */
export function bypassesScratchOwner(source:string):boolean {
  return /\b(?:option_)?env!\s*\(\s*"CARGO_TARGET_TMPDIR"/.test(source);
}
