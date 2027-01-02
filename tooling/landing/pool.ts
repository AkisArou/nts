import {TreePin} from './tree-pin.ts';
import {gitArguments} from "../gate/git-arguments/main.ts";
import {rebuildIndexArguments} from "../gate/worktree-index.ts";
// The worktree pool, elastic (docs/workflow.md, "The machine"). A task takes a
// free tree, warm with the cargo target the task before it built; when every
// tree is held, the pool grows by one, while the disk is above its floor. The
// full check's hourly upkeep removes free trees idle for half a day, and those
// where no new tree goes, and keeps two warm, so the pool is as large as the
// work, not a number chosen in advance.
//
//   node tooling/landing/pool.ts status                    full status in text
//   node tooling/landing/pool.ts status --json              fast status: runs nothing in a tree, null where it did not look
//   node tooling/landing/pool.ts status --json --details    full status in JSON
//   node tooling/landing/pool.ts take <branch>          a tree on the task's branch at the newest main
//   node tooling/landing/pool.ts take --issue <N> [--slug <words>]   the same, on issue N's branch (tooling/tasks/branch.ts)
//   node tooling/landing/pool.ts attach <branch> | detach <branch>   worker presence; keep the task's checkout
//   node tooling/landing/pool.ts record <tree|path|branch>
//                                                       the tree's record follows the branch it holds, after
//                                                       `git switch` or `git branch -m` there
//   node tooling/landing/pool.ts give <branch|tree> [--discard]
//                                                       give a tree back, detached at main and warm;
//                                                       --discard drops the task: its uncommitted work
//                                                       and its branch, here and on GitHub
//   node tooling/landing/pool.ts init <n>               prewarm trees 1..n that are missing; never a cap
//   node tooling/landing/pool.ts prune                  the hourly upkeep, by hand
//
// A refusal that changed nothing and can succeed when asked again exits 75
// (EX_TEMPFAIL, `PoolRetry`), naming why; a scheduler waits and asks again:
//   - `take`, `attach` and `init`: the disk is below its floor even after
//     reclamation (`PoolFull`): wait for a tree to be given back, or for disk;
//   - `take` and `attach`: a gate run or disk reclamation holds the tree's
//     resource lock (`TreeInUse`);
//   - `take` and `give`: the checkout changed or its HEAD is detached while
//     its worker is attached (`TreeCheckoutChanged`);
//   - `give`: a live process's use of the tree could not be
//     observed completely (`PoolOwnershipUnavailable`, tree-users.ts), so
//     nothing certifies the tree idle.
// `detach` records that the task's worker has gone, and exits 0. It changes no
// disk admission: reclamation may then offer the tree's Cargo output, and
// proves the tree unused before it removes anything.
// Every other error exits 1, a defect or an unreadable pool or Git path among
// them. `give` refuses, exit 1, a tree any live process uses -- the asking
// agent's own shell or session with its working directory there included:
// give a tree back from outside it. `status` reports a failed observation on
// its tree's row and goes on. A landing's `release` and the upkeep's `prune`
// never refuse for one tree: a tree in use, or one whose use could not be
// observed, stays on its landed branch with why, and the next upkeep retries it.
//
// A detached checkout is available only when it is clean and its worker
// presence, pins and process users certify it idle. A task may still hold
// its tree with HEAD detached. The landing check gives a task's tree
// back when the task lands; a tree with uncommitted changes is never reset or
// removed, so nothing left in it is lost -- `give --discard` is the person's
// decision. Nor is a tree reset while a process uses it (tree-users.ts): such a
// tree, or one with work left in it, stays on its landed branch with a ref
// naming the commit that landed (LANDED_REFS), and the next upkeep resets it
// once nothing uses it and nothing is left in it.
import { spawnSync } from "node:child_process";
import { existsSync, lstatSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { runAsCommand } from "../differential/command-entry/main.ts";
import { deleteBranch, revParse, sharedCheckout, worktrees, type BranchOutcome, type Git, type GitResult, type Worktree } from "./git.ts";
import { linkTree } from "../inputs/linker.ts";
import { issueBranch } from "../tasks/branch.ts";
import { describeUsers, treeUsers, TreeOwned, TreeOwnershipUnavailable, type TreeProcessOptions, type TreeUser } from "./tree-users.ts";
import {DiskCapacity,type DiskReading,type DiskUpkeep} from '../gate/disk-capacity.ts';
import {completedBuild} from '../gate/build-completion.ts';
import type {HostObservations} from '../gate/host-observations.ts';
import {describeReclamation,type TrashEntry,type ReclaimReport} from '../gate/disk-reclamation.ts';
import {workerPresence,writeWorkerPresence,assertWorkerPresenceWritable,removeWorkerPresence,migrateWorkerPresence,migrationPending,type WorkerPresence} from './pool-presence.ts';
import {GateResource} from '../gate/gate-resource.ts';
import {ADDED_FROM,poolAt,poolFolders,treeName,treePath,POOL_HOME,type PoolFolders} from '../gate/pool-folders.ts';
export {POOL_HOME,isPoolTree} from '../gate/pool-folders.ts';

const GB = 2 ** 30, HOUR = 3_600_000;
/** Where a branch is marked for checkout and local ref cleanup at the landed commit. */
export const LANDED_REFS = "refs/nts/landed/";
/** A free tree idle longer than this goes in the hourly upkeep: its checkout and build output are 7 to 15 GB. */
export const IDLE_LIMIT_MS = 12 * HOUR;
/** Parked tasks resume in the tree they left, so held trees wait longer than IDLE_LIMIT_MS. */
const HELD_IDLE_MS = 7 * 24 * HOUR;
/** The free trees the upkeep always keeps, warm for the next tasks. */
export const WARM_MINIMUM = 2;
/** How long the upkeep waits for another command's pool operation: the longest, a `take` that lays out a checkout, is under a minute. */
export const OPERATION_WAIT_MS = 120_000;
const OPERATION_POLL_MS = 250;

/** "landed": held by a task that landed while its tree was in use or had work left in it, and reset once neither holds. */
export type TreeState = "free" | "held" | "held-detached" | "landed" | "dirty" | "missing";
export type PoolTree<Changes extends string[] | null = string[]> = {
  name: string; path: string; state: TreeState; branch: string | null; head: string; changes: Changes; ahead: number; behind: number;
  /** When the tree's HEAD last moved (ms since the epoch): a task taking it, committing in it, or giving it back. */
  movedAt: number | null;
  presence?:WorkerPresence;
};
/** A tree as status shows it, with its observed process users (tree-users.ts). */
export type StatusTree = PoolTree & {
  users: TreeUser[];
  /** The observation could not establish ownership. Never an idle verdict. */
  ownershipError?: string;
};
/** A tree with its cargo target measured; null when it has none yet. */
export type MeasuredTree<T extends PoolTree<string[] | null> = PoolTree> = T & { targetBytes: number | null };
type Checkout = {name:string;path:string;checkout?:Worktree;presence?:WorkerPresence};
/** Whether the pool's filesystem is at or above its floor, by statfs: the one
 * condition for another tree, as for every other job's disk. */
export type Room = {
  ok: boolean; freeBytes: number; floorBytes: number; mount: string;
  /** Why not, when not: the line a scheduler shows while it waits. */
  why: string | null;
};
export type Inputs = (tree: string) => void;
export type PoolOptions = {
  /** Where `give --discard` deletes the task's branch too; null for nowhere. */
  remote?: string | null;
  effects?: PoolEffects;
  /** A fixture owns the complete disk and allocated-byte observations. */
  host?:HostObservations;
  /** A fixture's owned process observation (tree-users.ts), read by the
   * production users rule; the pool supplies its registered run trees. */
  processes?:Omit<TreeProcessOptions,'runTrees'>;
  /** Replaces the users rule entirely: failure injection in tests only. */
  users?:(tree:string)=>TreeUser[];
  reclamation?:NonNullable<ConstructorParameters<typeof DiskCapacity>[0]>['reclamation'];
  /** A tree's cargo target in bytes on disk, or null when it has none. */
  targetBytes?: (tree: string) => number | null;
};
export type Given = { tree: PoolTree; branch: BranchOutcome[] };
type PresenceUpkeep = {
  /** Presence records rewritten in the version-1 shape (pool-presence.ts). */
  migrated: PoolTree[];
  detachWaiting: { tree: PoolTree; why: string }[];
};
/**
 * The upkeep's work: landed trees reset now that nothing uses them, with what
 * became of their branch here; landed trees still kept, and why; free trees
 * removed; and free trees that could not be.
 */
export type Pruned = PresenceUpkeep & {
  released: { tree: PoolTree; branch: string; outcome: BranchOutcome[] }[]; waiting: { tree: PoolTree; why: string }[];
  branchCleanups: { branch: string; outcome: BranchOutcome }[];
  removed: Pick<PoolTree,'name'|'path'>[]; kept: { tree: PoolTree; why: string }[]; free: number;
  reclamation:DiskUpkeep|null;
};

/** A refusal that changed nothing and can succeed when asked again later: exit 75 (EX_TEMPFAIL). */
export abstract class PoolRetry extends Error {}
export const RETRY_EXIT = 75;
/** The CLI's exit code for a refusal: retryable ones exit 75, every other error 1. */
export const poolExit = (error: unknown): number => error instanceof PoolRetry ? RETRY_EXIT : 1;

/** The machine cannot host another tree now: `room` says why. */
export class PoolFull extends PoolRetry {
  readonly room: Room;
  constructor(room: Room) { super(`the machine cannot host another tree: ${room.why}`); this.room = room; }
}
/** A gate run or disk reclamation holds the tree's resource lock, so a task cannot take or attach it now. */
export class TreeInUse extends PoolRetry {
  readonly tree: string;
  constructor(tree: string) { super(`tree resource lock is held for ${tree}: a gate run or disk reclamation is using it; ask again once it ends`); this.tree = tree; }
}

/** Git can change a checkout independently of the pool's locks. */
class TreeCheckoutChanged extends PoolRetry {}

/** Git refused to switch this checkout. Other checkouts can still be reset. */
class TreeSwitchRefused extends Error {}

/** A live process lacks enough owned evidence to decide which tree it uses. */
export class PoolOwnershipUnavailable extends PoolRetry {
  constructor(cause:TreeOwnershipUnavailable){super(cause.message,{cause});}
}

/** An ownership reading for a pool operation: one that could not complete is asked again later. */
function observed<T>(read:()=>T):T{
  try{return read();}
  catch(error){if(error instanceof TreeOwnershipUnavailable)throw new PoolOwnershipUnavailable(error);throw error;}
}

function run(git: Git, args: readonly string[], cwd: string) {
  const r = spawnSync("git", gitArguments(args), { cwd, env: git.env ?? process.env, encoding: "utf8", maxBuffer: 64 << 20 });
  return { status: r.status ?? 1, stdout: (r.stdout ?? "").trim(), stderr: (r.stderr ?? "").trim() };
}
const STATUS_ARGS = ["status", "--porcelain", "--untracked-files=normal"];
const HEAD_LOG_ARGS = ["reflog", "-1", "--date=unix", "--format=%gd", "HEAD"];
const HEAD_PATH_ARGS = ["rev-parse", "--path-format=absolute", "--git-path", "HEAD"];
const distanceArgs = (main:string,head:string) => ["rev-list", "--left-right", "--count", `${main}...${head}`];
const changeLines = (status:string) => status.split("\n").filter(Boolean);
const reflogTime = (r:GitResult) => {
  const at = /@\{(\d+)\}/.exec(r.stdout)?.[1];
  return r.status === 0 && at ? Number(at) * 1000 : null;
};
const missingCheckout = ({name,path,presence}:Checkout):PoolTree => ({
  name, path, state: "missing", branch: null, head: "", changes: [], ahead: 0, behind: 0, movedAt: null, presence,
});
function heldState(tree:Worktree,presence:WorkerPresence|undefined,landed:ReadonlyMap<string,string>):TreeState|null {
  if (tree.branch !== null) return landed.get(tree.branch) === tree.head ? "landed" : "held";
  return presence?.state === "attached" ? "held-detached" : null;
}
function checkoutRow<Changes extends string[]|null>(
  {name,path,presence}:Checkout, tree:Worktree, held:TreeState|null, changes:Changes, distance:string, movedAt:number|null,
):PoolTree<Changes> {
  const [behind, ahead] = distance.split(/\s+/).map(Number);
  const state = held ?? (changes?.length ? "dirty" : "free");
  return { name, path, state, branch: tree.branch, head: tree.head, changes, ahead: ahead ?? 0, behind: behind ?? 0, movedAt, presence };
}
const taskBranch = (branch: string) => /^[A-Za-z0-9._/-]+$/.test(branch) && branch !== "main" && !branch.startsWith("-") && !branch.includes("..");
const taskOf = (tree: Pick<PoolTree,'branch'|'presence'>) => tree.branch ?? (tree.presence?.state === 'attached' ? tree.presence.recordedBranch ?? null : null);
/** 1 for a tree with a cargo target, which a task reuses instead of building cold. */
const compatible = (tree: PoolTree, completed: typeof completedBuild) => (['nts-dev','clippy'] as const).every(name=>completed(tree.path,name,join(tree.path,'target',name))) ? 1 : 0;

/** A target's bytes on disk, as the gate measures its temporaries (`du -sx -B1`); null when there is no target. */
export function duTarget(tree: string): number | null {
  const target = join(tree, "target");
  try { if (!lstatSync(target).isDirectory()) return null; } catch { return null; }
  const r = spawnSync("du", ["-sx", "-B1", "--", target], { encoding: "utf8" });
  const bytes = Number((r.stdout ?? "").split("\t")[0]);
  if (r.status !== 0 || !Number.isFinite(bytes)) throw new Error(`cannot measure ${target}: ${(r.stderr ?? "").trim() || `du exited ${r.status}`}`);
  return bytes;
}

/** Probe or clear only the aliases at the target root and its immediate children. */
function targetLinks(tree: string, unlink = false): boolean {
  const target = join(tree, "target"), info = lstatSync(target, { throwIfNoEntry: false });
  if (!info?.isSymbolicLink() && !info?.isDirectory()) return false;
  // Keep link selection and removal in one physical walk, including when target itself is a link.
  const action = unlink ? ["-delete"] : ["-printf", "link", "-quit"];
  const result = spawnSync("find", ["-P", target, "-maxdepth", "1", "-type", "l", ...action], { encoding: "utf8" });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new TreeCheckoutChanged(result.stderr.trim() || `find did not finish in ${target}`);
  return result.stdout !== "";
}

/** The pool's trees that Git registers: those whose gate-run receipts may
 * attribute an unreadable process. */
export function registeredRunTrees(pool:PoolFolders,registered:readonly {path:string}[]):string[]{
  return registered.map(row=>resolve(row.path)).filter(path=>treeName(pool,path)!==null);
}

/** A pool operation observes repository and ownership state through these ports. */
export type PoolEffects = {
  folders: typeof poolAt;
  run: typeof run;
  worktrees: typeof worktrees;
  revParse: typeof revParse;
  deleteBranch: typeof deleteBranch;
  list(path:string):string[];
  exists(path:string):boolean;
  read(path:string):string;
  mtime(path:string):number;
  clock():number;pause(ms:number):void;
  capacity: (options: ConstructorParameters<typeof DiskCapacity>[0]) => DiskCapacity;
  pin: typeof TreePin.open;
  treeResource(path:string): {close():void} | null;
  completedBuild: typeof completedBuild;
  presence(tree:string,branch:string|null):WorkerPresence|undefined;
  assertPresenceWritable: typeof assertWorkerPresenceWritable;
  writePresence: typeof writeWorkerPresence;
  removePresence: typeof removeWorkerPresence;
  migrationPending: typeof migrationPending;
  migratePresence: typeof migrateWorkerPresence;
  targetLinks?: typeof targetLinks;
};

const livePoolEffects: PoolEffects = {
  folders:poolAt, run, worktrees, revParse, deleteBranch, list:readdirSync, exists:existsSync, read:path=>readFileSync(path,'utf8'), mtime:path=>statSync(path).mtimeMs,
  clock:Date.now, pause:ms=>{Atomics.wait(new Int32Array(new SharedArrayBuffer(4)),0,0,ms);}, capacity: options=>new DiskCapacity(options),
  pin: (path,create)=>TreePin.open(path,create), treeResource:path=>GateResource.tryAcquire(path),
  completedBuild, presence:workerPresence, assertPresenceWritable:assertWorkerPresenceWritable, writePresence:writeWorkerPresence,
  removePresence:removeWorkerPresence, migrationPending, migratePresence:migrateWorkerPresence,
  targetLinks,
};

export class Pool {
  readonly dir: string; readonly folders: PoolFolders; readonly git: Git; readonly inputs: Inputs; readonly remote: string | null;
  private readonly effects: PoolEffects;
  readonly capacity:DiskCapacity;private readonly users:(tree:string,ownPin?:TreePin)=>TreeUser[];private readonly target: (tree: string) => number | null;
  constructor(dir: string, git: Git, inputs: Inputs = () => {}, options: PoolOptions = {}) {
    this.effects=options.effects??livePoolEffects;
    this.folders = this.effects.folders(dir); this.dir = this.folders.dir; this.git = git; this.inputs = inputs; this.remote = options.remote === undefined ? "origin" : options.remote;
    this.capacity=this.effects.capacity({env:git.env,host:options.host,pool:{...this.folders,git},reclamation:options.reclamation});
    this.target = options.targetBytes ?? duTarget;
    const users=options.users??((tree:string,ownPin?:TreePin)=>treeUsers(tree,{
      ...options.processes,self:undefined,ownPin,runTrees:registeredRunTrees(this.folders,this.effects.worktrees(this.git)),
    }));
    this.users=(tree,ownPin)=>observed(()=>{
      const pins=TreePin.users(tree,ownPin);
      return pins.length?pins:users(tree,ownPin);
    });
  }

  private checked(args: readonly string[], cwd: string, Failure: new (message: string) => Error = Error): string {
    const result = this.effects.run(this.git, args, cwd);
    if (result.status !== 0) throw new Failure(`git ${args.join(" ")} in ${cwd}: ${result.stderr || `exit ${result.status}`}`);
    return result.stdout;
  }

  private names(): string[] {
    return poolFolders(this.folders).flatMap(folder => {
      try { return this.effects.list(folder).filter(name => treeName(this.folders,join(folder,name)) !== null); }
      catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return []; throw error; }
    }).sort((a, b) => Number(a) - Number(b));
  }
  /** When the tree's HEAD last moved: its reflog's newest entry, else its HEAD file's change. */
  private movedAt(path: string): number | null {
    return reflogTime(this.effects.run(this.git, HEAD_LOG_ARGS, path))
      ?? this.headMtime(this.effects.run(this.git, HEAD_PATH_ARGS, path));
  }
  private headMtime(head: GitResult): number | null {
    try { return head.status === 0 ? this.effects.mtime(head.stdout) : null; } catch { return null; }
  }
  /** Each branch marked landed, at the commit that landed (LANDED_REFS). */
  landed(): Map<string, string> {
    return new Map([...this.refs(LANDED_REFS)].map(([ref,sha])=>[ref.slice(LANDED_REFS.length),sha]));
  }
  private refs(prefix:string):Map<string,string>{
    const listed=this.checked(['for-each-ref','--format=%(objectname) %(refname)',prefix],this.git.root);
    return new Map(listed.split('\n').filter(Boolean).map(line=>{const [sha,ref]=line.split(' ');return [ref!,sha!];}));
  }
  private mark(branch: string, sha: string): void { this.checked(["update-ref", `${LANDED_REFS}${branch}`, sha], this.git.root); }
  private forget(branch: string | null): void { if (branch) this.checked(["update-ref", "-d", `${LANDED_REFS}${branch}`], this.git.root); }
  private forgetLanded(branch:string,landed:string):void{
    const ref=LANDED_REFS+branch;
    const r=this.effects.run(this.git,['update-ref','-d',ref,landed],this.git.root);
    if(r.status!==0&&this.landed().get(branch)===landed)throw Error(`cannot remove ${ref}: ${r.stderr||`exit ${r.status}`}`);
  }
  private checkouts(names:string[],worktrees=this.effects.worktrees(this.git)) {
    const registered = new Map(worktrees.map(t => [resolve(t.path), t]));
    return names.map(name=>{
      const path=treePath(this.folders,name),tree=registered.get(path);
      const checkout=tree&&this.effects.exists(join(path,'.git'))?tree:undefined;
      return {name,path,checkout,branch:checkout?.branch??null,presence:this.effects.presence(path,tree?.branch??null)};
    });
  }
  /** Checkout and presence observations, before inspecting any process users. */
  private inventory(names=this.names()): PoolTree[] {
    const main = this.effects.revParse(this.git, "refs/heads/main"), landed = this.landed();
    return this.checkouts(names).map(row => {
      const {path,checkout:tree,presence} = row;
      if (!tree) return missingCheckout(row);
      const changes = changeLines(this.checked(STATUS_ARGS, path));
      const distance = this.checked(distanceArgs(main,tree.head), path);
      return checkoutRow(row,tree,heldState(tree,presence,landed),changes,distance,this.movedAt(path));
    });
  }
  /** A failed ownership observation keeps the tree and names the failure. */
  private observeUsers(tree: PoolTree, ownPin?:TreePin): StatusTree {
    const state=tree.branch===null?'held-detached':tree.state;
    try { const users=this.users(tree.path,ownPin); return { ...tree, state:users.length?state:tree.state, users }; }
    catch (error) { if (error instanceof PoolOwnershipUnavailable) return { ...tree, state, users: [], ownershipError: error.message }; throw error; }
  }

  trees(): PoolTree[] {
    return this.inventory().map(tree=>tree.state==='free'||tree.state==='dirty'?this.observeUsers(tree):tree);
  }

  statusTrees(): StatusTree[] {
    return this.inventory().map(tree=>this.statusRow(tree));
  }
  private statusRow(tree:PoolTree):StatusTree {
    return tree.state==='free'||tree.state==='dirty'||tree.state==='landed'
      ?this.observeUsers(tree):{ ...tree, users: [] };
  }

  /**
   * The trees for a scheduler that asks every few seconds: no command runs in a
   * tree and no process is looked at. What is left out is null. `free` says no
   * task holds the tree; `take` decides whether it is clean and unused.
   */
  summaryTrees():PoolTree<null>[] {
    const landed = this.landed(), distances = this.distances();
    return this.checkouts(this.names()).map(row => {
      const {path,checkout:tree,presence} = row;
      if (!tree) return { ...missingCheckout(row), changes: null };
      let distance = distances.get(tree.head);
      if (distance === undefined) distances.set(tree.head,distance=this.checked(distanceArgs("refs/heads/main",tree.head),this.git.root));
      return checkoutRow(row,tree,heldState(tree,presence,landed),null,distance,this.headMoved(path));
    });
  }
  /** Each branch tip's distance from main ("behind ahead"), by one command. */
  private distances():Map<string,string> {
    const listed=this.checked(['for-each-ref','--format=%(objectname) %(ahead-behind:refs/heads/main)','refs/heads'],this.git.root);
    return new Map(listed.split('\n').filter(Boolean).map(line=>{const [sha,ahead,behind]=line.split(' ');return [sha!,`${behind} ${ahead}`];}));
  }
  /** `movedAt` from the checkout's own files: its reflog's last line, else its HEAD's change. */
  private headMoved(path:string):number|null {
    try {
      const gitDir=/^gitdir: (.+)$/m.exec(this.effects.read(join(path,'.git')))?.[1];
      if(gitDir===undefined)return null;
      let log='';
      try { log=this.effects.read(join(gitDir,'logs/HEAD')); } catch { /* a repository without reflogs */ }
      const at=/> (\d+) [+-]\d{4}(?:\t.*)?\n?$/.exec(log)?.[1];
      return at===undefined?this.effects.mtime(join(gitDir,'HEAD')):Number(at)*1000;
    } catch { return null; }
  }
  /** Each tree, with its target measured. */
  measured<T extends PoolTree>(trees: readonly T[]): MeasuredTree<T>[] { return trees.map(t => ({ ...t, targetBytes: this.target(t.path) })); }

  /** The folder whose free trees `take` hands out: the added one while its disk is above its floor, else the home. */
  private freeFolder(): string {
    const {dir,added}=this.folders;
    return added!==undefined&&this.capacity.reading(added).admitted?added:dir;
  }
  /** The folder a new tree is made in: the one whose disk has more room above its own floor. */
  private newFolder(): string {
    const {dir,added}=this.folders;
    if(added===undefined||this.freeFolder()===dir)return dir;
    const above=(folder:string)=>{const {freeBytes,floorBytes}=this.capacity.reading(folder);return freeBytes-floorBytes;};
    return above(dir)>above(added)?dir:added;
  }
  /** Whether a disk can host one more tree (`Room`): statfs only. */
  room(): Room { return roomOf(this.capacity.reading(this.newFolder())); }
  /** A take's disk admission: below the floor, reclamation runs once to the
   * high watermark; still below it, `PoolFull` refuses before anything changed. */
  private admit(tree:string,previous?:ReclaimReport|null):void{
    const folder=dirname(tree);
    const {reading,reclamation}=previous===undefined?this.capacity.paced(folder).read():{reading:this.capacity.reading(folder),reclamation:previous};
    if(!reading.admitted){const room=roomOf(reading);throw new PoolFull({...room,why:room.why+describeReclamation(reclamation)});}
  }

  /** One pool operation: refused at once while another runs, unless the caller waits up to `waitMs` for it. */
  private locked<T>(body: () => T, waitMs = 0): T {
    let left = waitMs;
    return this.capacity.poolOperation(body, () => { throw new TreeInUse(this.dir); }, () => {
      if (left <= 0) return false;
      this.effects.pause(OPERATION_POLL_MS);
      left -= OPERATION_POLL_MS;
      return true;
    });
  }

  /** The FD is the ownership fence that pre-intent resetters already read. */
  private pinned<T>(path:string,create:boolean,body:(pin:TreePin)=>T):T{
    return this.capacity.poolTarget(path,()=>{
    let pin:TreePin|undefined;
    try{
      this.capacity.transactions.run('pool-tree-pin',path,()=>{pin=this.effects.pin(path,create);});
      return body(pin!);
    }finally{
      if(pin)try{
        if(pin.emptyPlaceholder())this.capacity.transactions.run('pool-placeholder-retire',path,()=>pin!.removePlaceholder());
      }finally{pin.close();}
    }
    });
  }

  /** A new tree, detached at main, with its inputs, when the disk can host it. */
  private grow(name: string,ownPin?:TreePin): void {
    const path=treePath(this.folders,name);
    if(!ownPin)return this.pinned(path,true,pin=>this.grow(name,pin));
    const room=roomOf(this.capacity.reading(dirname(path)));
    if (!room.ok) throw new PoolFull(room);
    this.checked(["worktree", "add", "-q", "--detach", path, "refs/heads/main"], this.git.root);
    this.inputs(path);
  }
  /** The lowest number of `folder` with no folder and no registered tree. */
  private nextName(folder: string): string {
    const registered = new Set(this.effects.worktrees(this.git).map(t => resolve(t.path)));
    for (let n = folder === this.folders.added ? ADDED_FROM : 1; ; n++) {
      const path=treePath(this.folders,String(n));
      if (!this.effects.exists(path) && !registered.has(path) && !this.effects.presence(path,null)) return String(n);
    }
  }

  /** Prewarm: create the trees 1..n that are missing, as the disk allows. Never a cap: `take` grows past it. */
  init(n: number): PoolTree[] {
    if (!Number.isSafeInteger(n) || n < 1) throw new Error(`a pool of ${n} trees`);
    if(!this.room().ok)this.capacity.reclaim(this.dir);
    return this.locked(() => {
      for (let i = 1; i <= n; i++) if (!this.effects.exists(join(this.dir, String(i)))) this.grow(String(i));
      return this.inventory();
    });
  }

  /**
   * A tree on `branch`: the task's own if it holds one; else a free tree in
   * the added folder, warm first; else a new one, on the disk with more room
   * above its floor. Free trees in the home are taken again only while the
   * added folder's disk is full, and otherwise the upkeep removes them. A new one is made when the disk can host it (`PoolFull` when it
   * cannot). The task's branch is checked out if it exists, else made at the
   * newest main. While a gate run or reclamation holds the chosen tree's
   * resource lock, `TreeInUse` refuses before anything changes. A task whose
   * checkout is detached retains its tree and must restore its branch to take it.
   */
  take(branch: string): PoolTree {
    if (!taskBranch(branch)) throw new Error(`not a task branch: ${branch}`);
    const previous=this.prepareAdmission(branch);
    return this.locked(() => {
      const unavailable=new Set<string>();
      for(;;){
        const trees=this.inventory(),mine=this.taskTree(trees,branch);
        if(mine){
          const result=this.pinned(mine.path,false,pin=>{
            // A legacy give already inside the shared lock finishes before
            // the pin publishes. Select again from the result it left behind.
            const current=this.taskTree(this.inventory([mine.name]),branch);
            if(!current)return null;
            this.requireTaskCheckout(current,branch);
            this.setPresence(current,'attached',pin,previous);this.inputs(current.path);
            return this.requireTaskCheckout(this.inventory([mine.name])[0]!,branch);
          });
          if(result)return result;continue;
        }
        const elsewhere=this.effects.worktrees(this.git).find(tree=>tree.branch===branch);
        if(elsewhere)throw new Error(`${branch} is checked out in ${elsewhere.path}, outside the pool`);
        const folder=this.freeFolder();
        const candidate=trees.filter(tree=>tree.state==='free'&&!unavailable.has(tree.name)&&dirname(tree.path)===folder)
          .sort((a,b)=>compatible(b,this.effects.completedBuild)-compatible(a,this.effects.completedBuild)||Number(a.name)-Number(b.name))
          .find(tree=>this.observeUsers(tree).state==='free');
        const name=candidate?.name??this.nextName(this.newFolder());
        const path=treePath(this.folders,name),lock=this.treeLock(path);
        try{
          const result=this.pinned(path,true,pin=>{
            this.admit(path,previous);
            const exists=this.effects.run(this.git,['rev-parse','--verify','--quiet',`refs/heads/${branch}`],this.git.root).status===0;
            const observed=this.inventory([name])[0]!;
            if(candidate){
              if(observed.state!=='free'||this.observeUsers(observed,pin).state!=='free')return null;
            }else{
              if(!pin.created||observed.state!=='missing'||observed.presence)return null;
              this.grow(name,pin);
            }
            // Plain Git can change the checkout while the process scan runs.
            const current=this.inventory([name])[0]!;
            if(current.state!=='free')return null;
            this.effects.assertPresenceWritable(path);
            // End an idle worker's old record before switching, so a failed
            // publication can be recovered as an unpublished hold on retry.
            if(current.presence?.state==='detached')this.effects.removePresence(path);
            this.checked(exists?['switch','-q',branch]:['switch','-q','-c',branch,'refs/heads/main'],path);
            this.checked(rebuildIndexArguments("HEAD"), path);
            const switched=this.requireTaskCheckout(this.inventory([name])[0]!,branch);
            this.publishPresence(path,branch,'attached');
            if(switched.state==='landed')this.forgetLanded(branch,switched.head);
            this.inputs(path);return this.requireTaskCheckout(this.inventory([name])[0]!,branch);
          });
          if(result)return result;
          unavailable.add(name);
        }finally{lock.close();}
      }
    });
  }

  private requireTaskCheckout(tree:PoolTree,branch:string):PoolTree{
    if(tree.presence?.recordedBranch&&tree.presence.diagnostic)throw Error(tree.presence.diagnostic);
    if(tree.branch!==branch){
      const observed=tree.state==='missing'?'checkout is missing':tree.branch===null?'HEAD is detached':'checked out '+tree.branch;
      throw new TreeCheckoutChanged(`cannot take ${branch} in ${tree.path}: ${observed}`);
    }
    return tree;
  }

  /** Reclaim, before the operation owner is taken, when the disk is below its
   * floor; the task's own tree is protected. */
  private prepareAdmission(branch:string):ReclaimReport|null{
    const tree=this.taskTree(this.inventory(),branch);
    const folder=tree?dirname(tree.path):this.newFolder();
    if(this.capacity.reading(folder).admitted)return null;
    return this.capacity.reclaim(folder,tree?[{root:tree.path,target:join(tree.path,'target')}]:[]);
  }
  /** Trash retains disk bytes until reclamation drains it. Status never deletes. */
  trash():TrashEntry[]{return this.capacity.trash();}

  private taskTree<T extends Pick<PoolTree,'branch'|'presence'> & {state?:TreeState}>(trees:readonly T[],branch:string):T|undefined{
    const mismatch=trees.find(tree=>tree.branch!==null&&tree.presence?.recordedBranch
      &&(tree.branch===branch||tree.presence.recordedBranch===branch));
    if(mismatch)throw Error(mismatch.presence!.diagnostic);
    return trees.find(tree=>tree.state!=='missing'&&taskOf(tree)===branch);
  }

  private find(asked: string): PoolTree {
    const trees = this.inventory();
    const tree = trees.find(t => t.name === asked || t.path === resolve(asked)) ?? this.taskTree(trees,asked);
    if (!tree) throw new Error(`no pool tree is ${asked}: ${trees.map(t => `${t.name} ${t.branch ?? t.state}`).join(", ")}`);
    return tree;
  }

  /** The tree's resource lock, held by this pool operation; `TreeInUse` while a gate run or reclamation holds it. */
  private treeLock(path:string):{close():void}{
    const lock=this.effects.treeResource(path+'.lock');
    if(!lock)throw new TreeInUse(path);
    return lock;
  }
  /** The task branch a presence record names; refuses a tree no task holds, or a record this reader cannot replace. */
  private presenceBranch(tree:PoolTree):string{
    const branch=taskOf(tree);
    if(!branch||tree.state==='missing')throw Error('worker presence requires a held task branch: '+tree.path);
    this.effects.assertPresenceWritable(tree.path);
    if(tree.presence?.diagnostic)throw Error(tree.presence.diagnostic);
    return branch;
  }
  /** Publish presence under the pool operation owner and the tree pin. An
   * attach of a detached tree is admitted like a take, since its output may
   * have been reclaimed; a detach is recorded at once. */
  private setPresence(tree:PoolTree,state:'attached'|'detached',ownPin?:TreePin,previous?:ReclaimReport|null):void{
    if(!ownPin)return this.pinned(tree.path,false,pin=>{
      const current=this.taskTree(this.inventory([tree.name]),taskOf(tree)!);
      if(!current)throw new TreeInUse(tree.path);
      return this.setPresence(current,state,pin,previous);
    });
    const branch=this.presenceBranch(tree);
    const publish=()=>this.publishPresence(tree.path,branch,state);
    if(state==='attached'&&tree.presence?.state==='attached'&&tree.state!=='landed'){
      if(tree.presence.unpublished)publish();
      return;
    }
    if(state==='detached'){publish();return;}
    // A detached or landed hold resumes only once no gate run or reclamation
    // holds its resource: either may be using or removing its output.
    const lock=this.treeLock(tree.path);
    try{this.admit(tree.path,previous);publish();}finally{lock.close();}
    if(tree.state==='landed')this.forget(branch);
  }
  private publishPresence(path:string,branch:string,state:WorkerPresence['state']):void{
    this.capacity.transactions.run('pool-presence',path,()=>{
      this.effects.writePresence(path,branch,state,this.capacity.host.wallNow());
      this.capacity.state.advance();
    });
  }
  attach(branch:string):PoolTree{return this.presence(branch,'attached');}
  detach(branch:string):PoolTree{return this.presence(branch,'detached');}
  /**
   * After a task renamed or switched its tree's branch by hand: the record
   * names the branch the tree holds, its worker attached. Nothing else is
   * repaired: an unreadable record, a detached HEAD, or a branch another
   * tree's record names is refused.
   */
  record(asked:string):PoolTree{
    return this.locked(()=>{
      const trees=this.inventory(),found=trees.find(tree=>tree.name===asked||tree.path===resolve(asked)||tree.branch===asked);
      if(!found)throw Error('no pool tree is '+asked);
      return this.pinned(found.path,false,()=>{
        const tree=this.inventory([found.name])[0]!,{branch,presence}=tree;
        if(branch===null)throw Error(`pool tree ${tree.name} holds no branch, HEAD is detached: switch to the task's branch there first`);
        if(presence?.diagnostic&&!presence.recordedBranch)throw Error(presence.diagnostic);
        const other=trees.find(row=>row.name!==tree.name&&row.presence?.recordedBranch===branch&&(row.branch!==null||row.presence.state==='attached'));
        if(other)throw Error(`pool tree ${other.name}'s record names ${branch} too: give that tree back, or switch it back, first`);
        if(presence?.diagnostic||presence?.unpublished)this.publishPresence(tree.path,branch,'attached');
        return this.inventory([tree.name])[0]!;
      });
    });
  }
  private presence(branch:string,state:'attached'|'detached'):PoolTree{
    const previous=state==='attached'?this.prepareAdmission(branch):undefined;
    return this.locked(()=>{
      const tree=this.taskTree(this.inventory(),branch);
      if(!tree)throw Error('no pool tree holds branch '+branch);
      this.setPresence(tree,state,undefined,previous);
      const current=this.inventory([tree.name])[0]!;
      if(state==='detached'&&(current.presence?.state!=='detached'||(current.branch??current.presence.recordedBranch)!==branch))
        throw Error(current.presence?.diagnostic??'branch changed without presence publication: '+tree.path);
      return current;
    });
  }

  /**
   * Give a tree back, detached at the newest main, its target kept warm. Its
   * branch stays: a task handed back keeps its work there. Uncommitted changes
   * refuse the give. `discard` drops the task: its uncommitted changes, and
   * its branch here and on the remote, by git.ts's rules -- each deletion
   * checks that the branch is still at the tip given back, and a remote
   * branch with commits the tip does not have is kept.
   */
  give(asked: string, { discard = false } = {}): Given {
    return this.locked(() => {
      const tree = this.find(asked);
      if (tree.state === "missing") throw new Error(`pool tree ${tree.name} is missing: ${tree.path}`);
      if (tree.changes.length && !discard) throw new Error(`pool tree ${tree.name} has uncommitted changes, kept: ${tree.changes.slice(0, 5).join("; ")}${tree.changes.length > 5 ? "; ..." : ""} (give it back with --discard to drop them)`);
      const reset = this.resetTree(tree, discard);
      if (reset.users.length) throw new Error(`cannot reset ${tree.path}: ${using(reset.users)} (a shell or editor with its working directory there counts too, the asking session's own included: give it back from outside the tree)`);
      const branch = discard && tree.branch ? this.effects.deleteBranch(this.git, tree.branch, tree.head, this.remote) : [];
      // A person's give decides for a landed tree too.
      this.forget(tree.branch);
      return { tree: this.inventory([tree.name])[0]!, branch };
    });
  }

  /**
   * After `branch` landed at `landed`: its tree, detached at main. A tree
   * with uncommitted changes, or one a process still uses (tree-users.ts), is
   * kept on its branch, marked landed at `landed`, and the upkeep resets it
   * once nothing uses it and nothing is left in it.
   */
  release(branch: string, landed: string): { tree: PoolTree | null; state: "reset" | "kept" | "none"; reason?: string } {
    return this.capacity.poolOperation(() => {
      this.markIfBranchAt(branch,landed);
      const tree = this.taskTree(this.inventory(),branch) ?? null;
      if (!tree) return { tree: null, state: "none" };
      if(tree.state==='held-detached')return {tree,state:'kept',reason:`pool tree ${tree.name} has detached HEAD while its worker is attached`};
      // Committed on past what landed: its task goes on there.
      if (tree.head !== landed) return { tree, state: "kept", reason: `pool tree ${tree.name} has commits past the one that landed, so it stays its task's` };
      const kept = (reason: string) => ({tree:this.inventory([tree.name])[0]!,state:'kept' as const,reason});
      if (tree.changes.length) return kept(`pool tree ${tree.name} has uncommitted changes: ${tree.changes.slice(0, 3).join("; ")}; it stays on its branch, and the next upkeep resets it once they are gone and nothing uses it`);
      let reset: { users: TreeUser[] };
      try { reset = this.resetTree(tree, false); }
      catch (error) {
        if (error instanceof TreeCheckoutChanged || error instanceof TreeSwitchRefused) return kept(error.message);
        if (error instanceof TreeOwned) return kept(`pool tree ${tree.name} stays on its branch: ${error.message}; the next upkeep resets it once nothing uses it`);
        if (!(error instanceof PoolOwnershipUnavailable)&&!(error instanceof TreeInUse)) throw error;
        return kept(`pool tree ${tree.name} stays on its branch: ${error.message}; the next upkeep resets it once a complete observation finds nothing uses it`);
      }
      if (reset.users.length) return kept(`pool tree ${tree.name} stays on its branch while ${using(reset.users)} (a shell or editor with its working directory there counts too); the next upkeep resets it once nothing does`);
      return { tree: this.inventory([tree.name])[0]!, state: "reset" };
    },()=>{
      // The landed ref queues a retry. Upkeep still certifies the checkout
      // and its owners under the pool lock before mutating it.
      this.markIfBranchAt(branch,landed);
      throw Error(`pool operation lock is held for ${this.dir}`);
    });
  }

  private markIfBranchAt(branch:string,landed:string):void{
    if(this.branchTip(branch)===landed)this.mark(branch,landed);
  }

  private branchTip(branch:string):string|null{
    const ref=`refs/heads/${branch}`;
    return this.refs(ref).get(ref)??null;
  }

  /** Local branch deletion shares the nonwaiting owner used by take and release. */
  cleanupLocalBranch(branch:string,landed:string,remove:()=>BranchOutcome):BranchOutcome{
    try{
      return this.capacity.poolOperation(()=>this.cleanLocalBranch(branch,landed,remove),
        ()=>{throw Error(`pool operation lock is held for ${this.dir}`);});
    }catch(error){return {where:'local',state:'kept',reason:(error as Error).message};}
  }

  /** Caller holds the pool operation lock. */
  private cleanLocalBranch(branch:string,landed:string,remove:()=>BranchOutcome):BranchOutcome{
    try{
      const slots=this.checkouts(this.names());
      const holder=this.taskTree(slots,branch);
      if(holder)return {where:'local',state:'kept',reason:`pool tree ${holder.name} still holds ${branch}`};
      const unknown=slots.find(slot=>slot.presence?.diagnostic&&!slot.presence.recordedBranch)?.presence?.diagnostic;
      if(unknown)return {where:'local',state:'kept',reason:unknown};
      const outcome=remove();
      if(outcome.state!=='kept')this.forgetLanded(branch,landed);
      return outcome;
    }catch(error){return {where:'local',state:'kept',reason:(error as Error).message};}
  }

  private deleteLandedBranch(branch:string,landed:string):BranchOutcome{
    return this.effects.deleteBranch(this.git,branch,landed,null,undefined,
      remove=>this.cleanLocalBranch(branch,landed,()=>remove(landed)))[0]!;
  }

  /**
   * A landed tree (`release`), reset now that nothing uses it and nothing is
   * left in it, its branch here deleted while it is still at the commit that
   * landed; else why it stays. A landed branch that moved on is its task's
   * again: its mark goes, and its tree stays held.
   */
  private settle(tree: PoolTree, landed: string): { outcome: BranchOutcome[] } | { why: string } | null {
    if (tree.head !== landed) { this.forgetLanded(tree.branch!,landed); return null; }
    const why = this.resetForUpkeep(tree);
    return why ? { why } : { outcome: [this.deleteLandedBranch(tree.branch!, landed)] };
  }

  private resetForUpkeep(tree: PoolTree, idleBefore?: number): string | null {
    if (tree.presence?.diagnostic) return tree.presence.diagnostic;
    if (tree.changes.length) return `it has uncommitted changes: ${tree.changes.slice(0, 3).join("; ")}`;
    if (idleBefore !== undefined && tree.branch === null) return "HEAD is detached";
    return this.upkeepRefusal(() => this.resetTree(tree, false, idleBefore));
  }

  private upkeepRefusal(work: () => { users: TreeUser[] }): string | null {
    try {
      const { users } = work();
      return users.length ? `${using(users)} (a shell or editor with its working directory there counts too)` : null;
    }
    catch (error) {
      if (error instanceof TreeCheckoutChanged || error instanceof TreeSwitchRefused || error instanceof TreeOwned) return error.message;
      if (error instanceof PoolOwnershipUnavailable||error instanceof TreeInUse) return `${error.message}; kept until a complete observation finds nothing uses it`;
      throw error;
    }
  }

  /**
   * Detach a tree at main -- unless a live process uses it: its users then
   * come back, and nothing changed. This is the one observation a reset
   * reads; its callers (give, release, upkeep) decide from its answer. They
   * retain the operation intent and tree resource throughout, so no take or
   * attach hands the tree out between the observation and the reset. `PoolOwnershipUnavailable` when no
   * complete observation certifies the tree idle.
   */
  private resetTree({ path, name, branch, head }: PoolTree, discard: boolean, idleBefore?: number): { users: TreeUser[] } {
    return this.withUnusedTree(path, () => {
      this.effects.assertPresenceWritable(path);
      const current = this.inventory([name])[0]!;
      if(current.presence?.diagnostic)throw new TreeCheckoutChanged(current.presence.diagnostic);
      if(current.state==='held-detached')throw new TreeCheckoutChanged('cannot reset '+path+': attached worker holds its detached checkout');
      if(current.branch!==branch||current.head!==head||current.state==='missing')throw new TreeCheckoutChanged('cannot reset '+path+': checkout changed during ownership observation');
      if (!discard && current.changes.length) throw new TreeCheckoutChanged('cannot reset '+path+': checkout has uncommitted changes');
      if (idleBefore !== undefined && (current.state !== "held" || current.movedAt === null || current.movedAt > idleBefore))
        throw new TreeCheckoutChanged('cannot reset '+path+': checkout is no longer idle');
      this.checked(discard ? ["checkout", "-q", "--detach", "--force", "refs/heads/main"]
        : ["switch", "-q", "--detach", "refs/heads/main"], path, TreeSwitchRefused);
      this.checked(rebuildIndexArguments("HEAD"), path);
      this.effects.removePresence(path);
      if (discard) this.checked(["clean", "-fdq", "-e", "third_party", "-e", "node_modules", "-e", "**/node_modules"], path);
    });
  }

  private withUnusedTree(path: string, work: () => void): { users: TreeUser[] } {
    const resource=this.treeLock(path);
    try{
      return this.pinned(path,false,pin=>{
        const users=this.users(path,pin);
        if(users.length)return {users};
        observed(()=>this.capacity.assertWorkerAbsent(path,pin));
        work();
        return {users};
      });
    }finally{resource.close();}
  }

  /** Rewrite version-2 presence in the shape historical probes can read. */
  migratePresence(waitMs = 0): PresenceUpkeep {
    const out: PresenceUpkeep = { migrated: [], detachWaiting: [] };
    if (!this.effects.exists(this.dir)) return out;
    const pending = this.checkouts(this.names()).filter(tree => {
      const branch=tree.branch??tree.presence?.recordedBranch;
      return tree.presence?.diagnostic || branch && this.effects.migrationPending(tree.path,branch);
    });
    for (const { name } of pending) {
      this.locked(() => {
        const tree = this.inventory([name])[0]!;
        if (tree.presence?.diagnostic) {
          out.detachWaiting.push({ tree, why: tree.presence.diagnostic });
          return;
        }
        const branch=tree.branch??tree.presence?.recordedBranch;
        if(!branch)return;
        const migrated = this.pinned(tree.path, false, () => this.capacity.transactions.run(
          'pool-presence-migrate', tree.path, () => this.effects.migratePresence(tree.path,branch)));
        if (migrated) out.migrated.push(this.inventory([name])[0]!);
      }, waitMs);
    }
    return out;
  }

  /**
   * The upkeep: first each landed tree is reset once nothing uses it and
   * nothing is left in it (`settle`). Then idle task trees go back with their
   * branches kept, and aliases in free targets are unlinked. Free trees idle longer than
   * `idleMs` go, cold ones first, then the longest idle, while more than
   * `keep` trees are free.
   * Each operation waits up to `OPERATION_WAIT_MS` for another command's; the shared pool lock never spans
   * a reset, scan or removal. `phase` is told as each phase starts and is
   * called back when it ends, so the hourly journal names a hang's phase.
   */
  prune({ idleMs = IDLE_LIMIT_MS, keep = WARM_MINIMUM, now = this.effects.clock(), phase = () => () => {}, log = () => {} }:
    { idleMs?: number; keep?: number; now?: number; phase?: (name: string) => () => void;
      /** Each reset, branch deletion and removal as it is done, so a pass that stops early has said it; `pruneLines` has the rest. */
      log?: (line: string) => void } = {}): Pruned {
    if(keep<WARM_MINIMUM)throw Error('pool upkeep must keep at least two warm targets');
    const out: Pruned = { released: [], waiting: [], branchCleanups: [], removed: [], kept: [], free: 0,reclamation:null,migrated:[],detachWaiting:[] };
    if (!this.effects.exists(this.dir)) return out;
    const timed = <T>(name: string, work: () => T): T => { const ended = phase(name), value = work(); ended(); return value; };
    timed("landed tree resets", () => {
      // The branch and its mark select a tree; its full inventory, under its own lock below, decides.
      const landed = this.landed();
      for (const { name } of this.checkouts(this.names()).filter(({ checkout, presence }) => checkout && heldState(checkout, presence, landed) === "landed")) {
        this.locked(() => {
          const tree = this.inventory([name])[0]!, landed = tree.branch ? this.landed().get(tree.branch) : undefined;
          if (landed === undefined) return;
          const settled = this.settle(tree, landed);
          if (settled && "why" in settled) out.waiting.push({ tree, why: settled.why });
          else if (settled) {
            log(`pool: reset tree ${name}, whose task ${tree.branch} landed, now that nothing uses it${settled.outcome.map(b => `; its branch here ${b.state}${b.reason ? ` (${b.reason})` : ""}`).join("")}`);
            out.released.push({ tree: this.inventory([name])[0]!, branch: tree.branch!, outcome: settled.outcome });
          }
        }, OPERATION_WAIT_MS);
      }
    });
    timed("worker presence migration", () => Object.assign(out, this.migratePresence(OPERATION_WAIT_MS)));
    // A mark survives checkout reset until local cleanup settles the branch.
    timed("landed branch cleanup", () => this.locked(() => {
      const held=new Set(this.checkouts(this.names()).map(taskOf));
      const attempted=new Set(out.released.map(row=>row.branch));
      for(const [branch,landed] of this.landed()){
        if(this.branchTip(branch)!==landed)this.forgetLanded(branch,landed);
        else if(!held.has(branch)&&!attempted.has(branch)){
          const outcome=this.deleteLandedBranch(branch,landed);
          out.branchCleanups.push({branch,outcome});
          log(`pool: local landed branch ${branch} ${outcome.state}${outcome.reason?` (${outcome.reason})`:''}`);
        }
      }
    }, OPERATION_WAIT_MS));
    timed("idle tree returns", () => {
      const before = now - HELD_IDLE_MS, landed = this.landed();
      for (const { name, path, checkout, presence } of this.checkouts(this.names())) {
        if (!checkout) continue;
        const state = heldState(checkout, presence, landed);
        if (state !== "held" && state !== "held-detached") continue;
        const movedAt = this.headMoved(path);
        if (movedAt === null || movedAt > before) continue;
        this.locked(() => {
          const tree = this.inventory([name])[0]!;
          if ((tree.state !== "held" && tree.state !== "held-detached") || tree.movedAt === null || tree.movedAt > before) return;
          const why = this.resetForUpkeep(tree, before);
          if (why) log(`pool: kept idle tree ${name} (${taskOf(tree) ?? path}): ${why}`);
          else log(`pool: gave back tree ${name} and kept its branch ${tree.branch}`);
        }, OPERATION_WAIT_MS);
      }
    });
    timed("free target links", () => {
      const landed = this.landed();
      for (const { name, path, checkout, presence } of this.checkouts(this.names())) {
        if (!checkout || heldState(checkout, presence, landed) !== null) continue;
        try {
          if (!this.effects.targetLinks?.(path)) continue;
          const why = this.locked(() => this.upkeepRefusal(() => this.withUnusedTree(path, () => {
            if (this.inventory([name])[0]!.state === "free") this.effects.targetLinks?.(path, true);
          })), OPERATION_WAIT_MS);
          if (why) log(`pool: kept target links in tree ${name}: ${why}`);
        } catch (error) {
          if (!(error instanceof TreeCheckoutChanged) && !['ENOENT', 'EACCES', 'EPERM'].includes((error as NodeJS.ErrnoException).code ?? '')) throw error;
          log(`pool: kept target links in tree ${name}: ${(error as Error).message}`);
        }
      }
    });
    out.reclamation=timed("disk reclamation", () => this.capacity.upkeep({before:now-idleMs,keep,newTrees:this.freeFolder(),
      removed:row=>log(`disk: removed ${row.root}, ${row.kind}, ${row.allocatedBytes} allocated bytes; free-space change ${row.freeBytesChange} bytes; ${row.facts.join('; ')}`)}));
    for(const {kind,root} of out.reclamation.removed){
      const name=kind==='unbuilt-checkout'?treeName(this.folders,root):null;
      if(name!==null)out.removed.push({name,path:root});
    }
    // Counted without the pool's lock, and with no command run in a tree: one `git status` in each held every take up for minutes.
    if (out.removed.length) {
      const landed = this.landed();
      out.free = this.checkouts(this.names()).filter(({ checkout, presence }) => checkout && heldState(checkout, presence, landed) === null).length;
    }
    return out;
  }

}

/** A tree's untracked inputs, linked from the shared checkout by the tree's own linker, for work. */
export function linkInputs(root: string): Inputs {
  return tree => linkTree(tree, "work", root);
}

const gb = (bytes: number) => `${(bytes / GB).toFixed(1)} GB`;
/** "pid 123 zsh (its working directory) uses it", "... use it". */
const using = (users: readonly TreeUser[]) => `${describeUsers(users)} still ${users.length === 1 ? "uses" : "use"} it`;
/** "4d 2h", "3h 12m", "7m". */
export function idleFor(ms: number): string {
  const m = Math.max(0, Math.floor(ms / 60_000)), h = Math.floor(m / 60), d = Math.floor(h / 24);
  return d ? `${d}d ${h % 24}h` : h ? `${h}h ${m % 60}m` : `${m}m`;
}

export function describePool(trees: readonly (PoolTree | StatusTree | MeasuredTree | MeasuredTree<StatusTree>)[], now = Date.now()): string {
  if (!trees.length) return "  no pool trees";
  return trees.map(t => {
    const owner=taskOf(t);
    const task = t.state === "landed" ? `landed ${owner}` : t.state === 'held-detached' && owner ? `held-detached task ${owner}` : owner ? `task ${owner}` : t.state;
    const where = t.state === "missing" ? "" : `${t.ahead ? `${t.ahead} ahead of main` : ""}${t.ahead && t.behind ? ", " : ""}${t.behind ? `${t.behind} behind` : ""}`;
    const changes = t.changes.length ? `, ${t.changes.length} uncommitted` : "";
    const ownership = !("users" in t) ? "" : t.ownershipError ? `, ownership observation failed; kept: ${t.ownershipError}`
      : t.users.length ? `, kept while ${using(t.users)}` : t.state === 'landed' && !t.changes.length ? ", reset at the next upkeep" : "";
    const idle = t.movedAt === null ? "" : `, idle ${idleFor(now - t.movedAt)}`;
    const target = "targetBytes" in t ? `, ${t.targetBytes === null ? "no target" : `target ${gb(t.targetBytes)}`}` : "";
    const presence=t.presence?.diagnostic?`, worker presence unknown: ${t.presence.diagnostic}`:t.presence?.state==='detached'?', worker detached':'';
    return `  ${t.name.padStart(2)}  ${t.path}  ${task}${where ? ` (${where})` : ""}${changes}${ownership}${idle}${target}${presence}`;
  }).join("\n");
}

/** A statfs reading as the pool's room. */
export function roomOf(reading:DiskReading):Room{
  return {ok:reading.admitted,freeBytes:reading.freeBytes,floorBytes:reading.floorBytes,mount:reading.mount,
    why:reading.admitted?null:`${gb(reading.freeBytes)} free on ${reading.mount}, below its ${gb(reading.floorBytes)} floor. Wait for a tree to be given back, or free disk.`};
}
export function describeRoom(room: Room): string {
  return room.ok ? `room for another tree (${gb(room.freeBytes)} free on ${room.mount}, ${gb(room.floorBytes)} floor)`
    : `no room for another tree: ${room.why}`;
}

/** What the pool's status says, for a scheduler (`status --json`). */
export function statusJson(dir: string, trees: readonly (MeasuredTree<PoolTree<string[] | null>> & Partial<Pick<StatusTree,'users'|'ownershipError'>>)[], room: Room, now = Date.now(),trash:readonly TrashEntry[]=[],version:2|3=2) {
  return {
    version, pool: dir, trash, idle_limit_ms: IDLE_LIMIT_MS, warm_minimum: WARM_MINIMUM,
    room: { ok: room.ok, free_bytes: room.freeBytes, floor_bytes: room.floorBytes, mount: room.mount, why: room.why },
    trees: trees.map(t => ({
      name: t.name, path: t.path, state: t.state, task: taskOf(t), head: t.head, ahead: t.ahead, behind: t.behind, uncommitted: t.changes?.length ?? null,
      moved_at: t.movedAt === null ? null : new Date(t.movedAt).toISOString(), idle_ms: t.movedAt === null ? null : Math.max(0, now - t.movedAt), target_bytes: t.targetBytes,
      users: t.users?.map(user => ({ pid: user.pid, command: user.command, where: user.where })) ?? null,
      ...(t.ownershipError?{ownership_error:t.ownershipError}:{}),
      ...(t.presence?{worker_presence:t.presence.diagnostic?'unknown':t.presence.state,detached_at:t.presence.detachedAt,
        presence_diagnostic:t.presence.diagnostic??null}:{}),
    })),
  };
}

/** Read-only reporting never turns an unknown owner into a reset decision. */
type PoolOutput={log:(line:string)=>void;error:(line:string)=>void};
export function reportPoolStatus(pool:Pool,json=false,output:Pick<PoolOutput,'log'>=console,now?:number):number{
  const trees=pool.measured(pool.statusTrees()),room=pool.room(),trash=pool.trash();
  if(json)output.log(JSON.stringify(statusJson(pool.dir,trees,room,now,trash),null,2));
  else output.log(`pool ${pool.dir}: ${trees.length} tree${trees.length===1?"":"s"}, ${describeRoom(room)}\n${describePool(trees,now)}`);
  if(!json)for(const entry of trash)output.log(`disk trash: ${entry.path}; ${entry.allocatedBytes??'unknown'} allocated bytes; age ${Math.floor(entry.ageMs/1000)}s${entry.ageMs>3_600_000?'; stuck drain':''}${entry.diagnostic?'; '+entry.diagnostic:''}`);
  return 0;
}

export function presenceUpkeepLines(upkeep: PresenceUpkeep): string[] {
  return [
    ...upkeep.migrated.map(tree => `pool: rewrote tree ${tree.name}'s worker presence (task ${tree.branch??tree.presence?.recordedBranch}) in the version-1 shape: ${tree.presence?.state}`),
    ...upkeep.detachWaiting.map(({ tree, why }) => `pool: worker presence unknown for tree ${tree.name}, task ${taskOf(tree)}: ${why}`),
  ];
}

/** What a finished upkeep kept, and why; `prune`'s log has said what it reset and removed. */
export function pruneLines(pruned: Pruned): string[] {
  const lines = presenceUpkeepLines(pruned);
  for (const { tree, why } of pruned.waiting) lines.push(`pool: kept tree ${tree.name} on its landed branch ${tree.branch}: ${why}`);
  for(const row of pruned.reclamation?.kept??[])if(!row.routine)lines.push(`disk: kept ${row.root}: ${row.reason}`);
  for (const { tree, why } of pruned.kept) lines.push(`pool: kept tree ${tree.name}, which could not be removed: ${why}`);
  if (pruned.removed.length) lines.push(`pool: ${pruned.free} checkout${pruned.free === 1 ? "" : "s"} without a task remain`);
  return lines;
}

function livePool(dir:string):Pool {
  const root = sharedCheckout();
  return new Pool(dir, { root }, linkInputs(root));
}

const POOL_USAGE = [
  "usage: pool.ts status [--json [--details]] | take <branch> | take --issue <N> [--slug <words>] | attach <branch> | detach <branch> | record <tree|path|branch> | give <branch|tree> [--discard] | init <n> | prune [--pool <dir>]",
  "status --json (version 3) runs nothing in a tree: uncommitted, users and target_bytes are null, and a free tree may have changes.",
  "Use --details for the full version 2 JSON, which measures them.",
].join("\n");

export function runPoolCommand(argv: string[], open:(dir:string)=>Pool=livePool, output:PoolOutput=console, now?:()=>number): number {
  if (argv.includes("--help")) { output.log(POOL_USAGE); return 0; }
  const value = (name: string) => { const at = argv.indexOf(name); return at >= 0 ? argv[at + 1] : undefined; };
  const dir = value("--pool") ?? POOL_HOME;
  const args = argv.filter((arg, i) => !["--pool", "--issue", "--slug"].includes(arg) && !["--pool", "--issue", "--slug"].includes(argv[i - 1]!));
  const [command] = args;
  const pool = open(dir);
  try {
    // A task's tree is taken by its issue: the branch rule (tooling/tasks/branch.ts) names its branch.
    const issue = value("--issue");
    const target = command === "take" && issue !== undefined ? issueBranch(Number(issue), value("--slug")) : args[1];
    if (command === "status" || command === undefined) {
      const json = args.includes("--json"), at = now?.();
      if (!json || args.includes("--details")) return reportPoolStatus(pool,json,output,at);
      const trees = pool.summaryTrees().map(tree => ({ ...tree, targetBytes: null }));
      output.log(JSON.stringify(statusJson(pool.dir,trees,pool.room(),at,pool.trash(),3),null,2));
      return 0;
    } else if (command === "take" && target) { const t = pool.take(target); output.log(`${t.path}\n  task ${taskOf(t)}, at ${t.head.slice(0, 12)}`); }
    else if((command==='attach'||command==='detach')&&target){const t=pool[command](target);output.log(`pool tree ${t.name}, task ${target}: ${t.presence!.state}`);}
    else if (command === "record" && target) { const t = pool.record(target); output.log(`pool tree ${t.name}, task ${t.branch}: ${t.presence!.state}`); }
    else if (command === "give" && target) {
      const given = pool.give(target, { discard: args.includes("--discard") });
      output.log(`pool tree ${given.tree.name} is free, at main ${given.tree.head.slice(0, 12)}`);
      for (const b of given.branch) output.log(`  branch ${b.where === "local" ? "here" : `on ${pool.remote}`}: ${b.state}${b.reason ? ` (${b.reason})` : ""}`);
    } else if (command === "init" && target) { pool.init(Number(target)); output.log(describePool(pool.statusTrees(),now?.())); }
    else if (command === "prune") {
      let said = false;
      const say = (line: string) => { said = true; output.log(line); };
      for (const line of pruneLines(pool.prune({ log: say }))) say(line);
      if (!said) output.log("pool: nothing to remove");
    }
    else { output.error(POOL_USAGE); return 2; }
    return 0;
  } catch (error) {
    output.error(`pool: ${(error as Error).message}`);
    return poolExit(error);
  }
}

runAsCommand(import.meta.url, () => runPoolCommand(process.argv.slice(2)));
