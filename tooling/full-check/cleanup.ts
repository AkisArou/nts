// Cleanup by age (docs/workflow.md, The machine). keep.json's `aged` rows are
// the only folders it looks in. Each folder directly inside one is a unit:
// it goes whole once nothing inside it has changed for the row's days, or it
// stays. A guard that cannot be read keeps everything in its root, by name.
//
//   node tooling/full-check/cleanup.ts [--dry-run]   path, size, age and rule of each folder it removes, or would
import {spawnSync} from 'node:child_process';
import {lstatSync,readFileSync,readdirSync,realpathSync,renameSync,rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {join,sep} from 'node:path';
import {pathToFileURL} from 'node:url';
import {assertNoUnitUsers} from '../gate/disk-reclamation.ts';
import {gitArguments} from '../gate/git-arguments/main.ts';
import {hostObservations} from '../gate/host-observations.ts';
import {removable} from '../gate/removable-tree.ts';
import {assertNoProcessUsers} from '../landing/tree-users.ts';
import {readKeep,type AgedRoot,type Keep} from './keep.ts';
import {layout} from './layout.ts';

/** The committed switch. While it is false every run is a dry run. */
export const CLEANUP_REMOVES: boolean = true;

const DAY = 86_400_000, GITHUB_LIMIT = 50_000;
/** A unit is renamed to this before its files go, so a stopped removal never leaves a half folder under its own name. */
const REMOVING = '.removing-';
const message = (error: unknown) => error instanceof Error ? error.message : String(error);
const gib = (bytes: number) => (bytes / 2 ** 30).toFixed(2) + ' GiB';

/** What the guards read; each read throws when it cannot answer. */
export type Guards = {
  /** Every issue and pull request by number: when it closed, or null while it is open. */
  issues: () => ReadonlyMap<number, number | null>;
  /** The full check's state and the commits of main and verified, as text. */
  fullCheck: () => string;
  /** The paths of the repository's checked-out worktrees. */
  worktrees: () => readonly string[];
  /** Throws, naming the holder, while a live process or unit uses the folder or a mount is inside it. */
  assertUnused: (path: string) => void;
};
export type Cleanup = {lines: string[]; removed: {path: string; bytes: number}[]; complete: boolean};

/** Why a unit's name keeps it, or null. */
function named(name: string, rule: AgedRoot, guards: Guards, now: number): string | null {
  if (rule.names === 'full-check') {
    const token = /^[0-9a-f]{12}/.exec(name)?.[0] ?? name;
    return guards.fullCheck().includes(token) ? 'named by the full check, main or verified' : null;
  }
  if (rule.names !== 'issue') return null;
  const issues = guards.issues(), last = Math.max(...issues.keys());
  // A number past the newest issue is a date or a size, not an issue.
  for (const number of (name.match(/\d+/g) ?? []).map(Number).filter(number => number <= last)) {
    const closed = issues.get(number);
    if (closed === undefined) return `GitHub knows no issue #${number}`;
    if (closed === null) return `issue #${number} is open`;
    if (now - closed < rule.days * DAY) return `issue #${number} closed less than ${rule.days} days ago`;
  }
  return null;
}

/** The newest change under `path` and its allocated bytes, never through a
 * link; null as soon as something changed after `since`. Names are bytes: one
 * that is not UTF-8 would name nothing. A folder closed to its owner is
 * judged by its own times, since nothing entered it while it was closed. */
function settled(path: string, since: number): {newest: number; bytes: number} | null {
  const device = lstatSync(path).dev, seen = new Set<number>();
  let newest = 0, bytes = 0;
  const walk = (entry: Buffer): boolean => {
    const info = lstatSync(entry), changed = Math.max(info.mtimeMs, info.ctimeMs);
    if (info.dev !== device || info.uid !== process.getuid?.()) throw Error(`${entry.toString()} is on another device or another user's`);
    if (changed > since) return false;
    newest = Math.max(newest, changed);
    if (!seen.has(info.ino)) { seen.add(info.ino); bytes += info.blocks * 512; }
    if (!info.isDirectory() || (info.mode & 0o500) !== 0o500) return true;
    return readdirSync(entry, {encoding: 'buffer'}).every(name => walk(Buffer.concat([entry, Buffer.from('/'), name])));
  };
  return walk(Buffer.from(path)) ? {newest, bytes} : null;
}

function discard(path: string): void {
  removable(path);
  rmSync(path, {recursive: true});
}

/** Judge every unit of every aged root, and remove what goes unless `dryRun`. */
export function cleanup(cache: string, keep: Record<string, Keep>, guards: Guards, now: number, dryRun: boolean): Cleanup {
  const result: Cleanup = {lines: [], removed: [], complete: true};
  for (const [name, rule] of Object.entries(keep)) {
    if (rule.kind !== 'aged') continue;
    const root = join(cache, name), shown = join('~/.cache', name), match = new RegExp(rule.match ?? '');
    try {
      if (!lstatSync(root, {throwIfNoEntry: false})) continue;
      if (realpathSync(root) !== join(realpathSync(cache), name)) throw Error('the root is a link');
      const units = readdirSync(root).sort().filter(unit => lstatSync(join(root, unit), {throwIfNoEntry: false})?.isDirectory());
      if (!dryRun) for (const unit of units) if (unit.startsWith(REMOVING)) discard(join(root, unit));
      const worktrees = guards.worktrees();
      // Read before anything goes: a root whose guard is unreadable loses nothing.
      if (rule.names === 'issue') guards.issues();
      else if (rule.names === 'full-check') guards.fullCheck();
      for (const unit of units) {
        if (unit.startsWith(REMOVING) || !match.test(unit) || rule.except?.[unit] !== undefined) continue;
        if (named(unit, rule, guards, now) !== null) continue;
        const path = join(root, unit);
        if (worktrees.some(tree => tree === path || tree.startsWith(path + '/'))) continue;
        try {
          const old = settled(path, now - rule.days * DAY);
          if (!old) continue;
          guards.assertUnused(path);
          if (!dryRun) {
            if (!settled(path, now - rule.days * DAY)) continue;
            const going = join(root, REMOVING + unit);
            renameSync(path, going);
            discard(going);
          }
          result.removed.push({path, bytes: old.bytes});
          result.lines.push(`${dryRun ? 'would remove' : 'removed'} ${join(shown, unit)}: ${gib(old.bytes)}, unchanged for ${Math.floor((now - old.newest) / DAY)} days (rule ${name}: ${rule.days} days)`);
        } catch (error) { result.lines.push(`kept ${join(shown, unit)}: ${message(error)}`); }
      }
    } catch (error) {
      result.complete = false;
      result.lines.push(`${shown}: nothing more removed: ${message(error)}`);
    }
  }
  const bytes = result.removed.reduce((sum, row) => sum + row.bytes, 0);
  result.lines.push(`${dryRun ? 'dry run, nothing removed: would remove' : 'removed'} ${result.removed.length} folders, ${gib(bytes)}`);
  return result;
}

/** One read for the whole pass, its failure included. */
function once<T>(read: () => T): () => T {
  let done: {value: T} | {error: unknown} | undefined;
  return () => {
    if (!done) try { done = {value: read()}; } catch (error) { done = {error}; }
    if ('error' in done) throw done.error;
    return done.value;
  };
}

/** Every path that reaches `path`: a folder of ~/.cache can be a bind mount of
 * the data disk, and a process or unit that came by the other path names that one. */
export function spellings(path: string, mounts: readonly string[]): string[] {
  const {dev, ino} = lstatSync(path), parts = path.split(sep);
  const same = (other: string) => { const info = lstatSync(other, {throwIfNoEntry: false}); return info?.dev === dev && info.ino === ino; };
  return [...new Set([path, ...mounts.flatMap(mount => parts.map((_, from) => join(mount, ...parts.slice(from)))).filter(same)])];
}

export function liveGuards(repo: string, cache: string): Guards {
  const read = (command: string, args: readonly string[]) => {
    const r = spawnSync(command, args, {cwd: repo, encoding: 'utf8', maxBuffer: 1 << 28});
    if (r.error || r.status !== 0) throw Error(`${command} ${args.slice(0, 3).join(' ')} failed: ${r.error?.message ?? r.stderr.trim()}`);
    return r.stdout;
  };
  return {
    issues: once(() => new Map(['issue', 'pr'].flatMap(kind => {
      const rows = JSON.parse(read('gh', [kind, 'list', '--state', 'all', '--limit', String(GITHUB_LIMIT), '--json', 'number,closedAt'])) as {number: number; closedAt: string | null}[];
      if (rows.length === 0 || rows.length === GITHUB_LIMIT) throw Error(`GitHub's ${kind} list is empty or cut short`);
      return rows.map(row => [row.number, row.closedAt === null ? null : Date.parse(row.closedAt)] as const);
    }))),
    fullCheck: once(() => readFileSync(layout(cache).state, 'utf8') + read('git', gitArguments(['rev-parse', 'refs/heads/main', 'refs/heads/verified']))),
    worktrees: once(() => read('git', gitArguments(['worktree', 'list', '--porcelain'])).split('\n').filter(line => line.startsWith('worktree ')).map(line => line.slice(9))),
    assertUnused: path => {
      const disk = hostObservations().disk(path);
      if (!disk.mountIdentity || disk.mount === path || disk.mountIdentity.descendants.length) throw Error('a mount is inside it');
      const paths = spellings(path, disk.mountIdentity.aliases);
      assertNoUnitUsers(paths);
      assertNoProcessUsers(paths);
    },
  };
}

export function runCleanup(repo: string, dryRun: boolean, now: number): Cleanup {
  const cache = join(homedir(), '.cache');
  return cleanup(cache, readKeep(), liveGuards(repo, cache), now, dryRun || !CLEANUP_REMOVES);
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const [option, ...rest] = process.argv.slice(2);
  if (rest.length || option !== undefined && option !== '--dry-run') throw Error('usage: cleanup.ts [--dry-run]');
  const result = runCleanup(process.cwd(), option === '--dry-run', hostObservations().wallNow());
  console.log(result.lines.join('\n'));
  process.exitCode = result.complete ? 0 : 1;
}
