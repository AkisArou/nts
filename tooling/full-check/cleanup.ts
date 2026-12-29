// Cleanup by age (docs/workflow.md, The machine). keep.json's `aged` rows are
// the only folders it looks in. Each folder directly inside one is a unit:
// it goes whole once nothing inside it has changed for the row's days, or it
// stays. One that main or an issue still cites stays, by name, until keep/
// holds what they cite. The build output in a closed issue's scratch, a folder
// of its own there, goes sooner by the same checks. A guard that cannot be
// read keeps everything in its root.
//
//   node tooling/full-check/cleanup.ts [--dry-run]   path, size, age and rule of each folder it removes, or would
import {spawnSync} from 'node:child_process';
import {existsSync,lstatSync,readFileSync,readdirSync,realpathSync,renameSync,rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {basename,dirname,join,sep} from 'node:path';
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

const DAY = 86_400_000;
const COPIES = 'nts-scratch/keep/index.tsv';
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
  /** The text of main's files and of every issue and comment, by who wrote it. */
  citations: () => ReadonlyMap<string, string>;
  /** The paths under ~/.cache that keep/index.tsv lists and whose copy is there. */
  copied: () => ReadonlySet<string>;
  /** The paths of the repository's checked-out worktrees. */
  worktrees: () => readonly string[];
  /** Throws, naming the holder, while a live process or unit uses the folder or a mount is inside it. */
  assertUnused: (path: string) => void;
};
export type Cleanup = {lines: string[]; removed: {path: string; bytes: number}[]; complete: boolean};

/** Why a unit's name keeps it, or null; with `closedDays`, how long its issues must have been closed. */
function named(name: string, rule: AgedRoot, guards: Guards, now: number, closedDays = rule.days): string | null {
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
    if (now - closed < closedDays * DAY) return `issue #${number} closed less than ${closedDays} days ago`;
  }
  return null;
}

const literal = (text: string) => text.replace(/[^\w]/g, '\\$&');
/** Who cites a path in `unit` that keep/ holds no copy of, or null. `unit` is
 * relative to ~/.cache; a run is also cited by its bare name, with or without
 * its time. A cited path that is not there stands for the folder it was in. */
function cited(unit: string, cache: string, guards: Guards): string | null {
  const name = basename(unit), folder = dirname(unit), run = /^(.+-[0-9a-f]{12})-(?:\d{8}T\d{6}Z|\d{13})/.exec(name) ?? /^\d{8}T\d{6}-\d+$/.exec(name);
  const forms = [folder === '.' ? `(?<=(?<!/keep)/)${literal(name)}` : `(?<![\\w-]|keep/)${literal(unit)}`,
    ...run ? [`(?<![\\w-]|keep/${literal(folder)}/)(?:${[...run].map(literal).join('|')})`] : []];
  const mention = new RegExp(`(?:${forms.join('|')})(?![\\w-]|\\.\\w)((?:/[\\w.+@%=~-]+)*)`, 'g');
  for (const [who, text] of guards.citations()) for (const [, inside] of text.matchAll(mention)) {
    let path = unit + inside!.replace(/[./]+$/, '');
    while (path !== unit && !lstatSync(join(cache, path), {throwIfNoEntry: false})) path = dirname(path);
    let copy = path;
    while (copy !== '.' && !guards.copied().has(copy)) copy = dirname(copy);
    if (copy === '.') return `${who} cites ${path}, which keep/index.tsv does not list`;
  }
  return null;
}

/** The newest change under `path` and its allocated bytes, never through a
 * link; null as soon as something changed after `since`. Names are bytes: one
 * that is not UTF-8 would name nothing. A folder closed to its owner is
 * judged by its own times, since nothing entered it while it was closed. With
 * `reads`, reading a file counts too; this walk reads folders only. */
function settled(path: string, since: number, reads = false): {newest: number; bytes: number} | null {
  const device = lstatSync(path).dev, seen = new Set<number>();
  let newest = 0, bytes = 0;
  const walk = (entry: Buffer): boolean => {
    const info = lstatSync(entry), changed = Math.max(info.mtimeMs, info.ctimeMs, reads && info.isFile() ? info.atimeMs : 0);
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
      guards.citations();
      guards.copied();
      if (rule.names === 'issue') guards.issues();
      else if (rule.names === 'full-check') guards.fullCheck();
      const goes = (unit: string, days: number): boolean => {
        const path = join(root, unit);
        if (worktrees.some(tree => tree === path || tree.startsWith(path + '/'))) return false;
        try {
          const old = settled(path, now - days * DAY, rule.reads);
          if (!old) return false;
          const citation = cited(join(name, unit), cache, guards);
          if (citation) throw Error(citation);
          guards.assertUnused(path);
          if (!dryRun) {
            if (!settled(path, now - days * DAY, rule.reads)) return false;
            const going = join(root, REMOVING + unit.replace('/', '-'));
            renameSync(path, going);
            discard(going);
          }
          result.removed.push({path, bytes: old.bytes});
          result.lines.push(`${dryRun ? 'would remove' : 'removed'} ${join(shown, unit)}: ${gib(old.bytes)}, unchanged for ${Math.floor((now - old.newest) / DAY)} days (rule ${name}: ${days} days)`);
          return true;
        } catch (error) { result.lines.push(`kept ${join(shown, unit)}: ${message(error)}`); }
        return false;
      };
      for (const unit of units) {
        if (unit.startsWith(REMOVING) || !match.test(unit) || rule.except?.[unit] !== undefined) continue;
        if (named(unit, rule, guards, now) === null && goes(unit, rule.days)) continue;
        if (!rule.output || !guards.issues().has(parseInt(unit)) || named(unit, rule, guards, now, 0) !== null) continue;
        const output = join(unit, rule.output.folder);
        if (lstatSync(join(root, output), {throwIfNoEntry: false})?.isDirectory()) goes(output, rule.output.days);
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
  const github = <Row>(path: string, fields: string) => {
    const rows = read('gh', ['api', '--paginate', `repos/{owner}/{repo}/${path}per_page=100`, '--jq', `.[] | {${fields}}`]).trim().split('\n').filter(Boolean).map(line => JSON.parse(line) as Row);
    if (rows.length === 0) throw Error(`GitHub's list of ${path} is empty`);
    return rows;
  };
  /** Issues and pull requests, which GitHub lists and numbers together. */
  const issues = once(() => github<{number: number; closed_at: string | null; title: string; body: string | null}>('issues?state=all&', 'number, closed_at, title, body'));
  return {
    issues: once(() => new Map(issues().map(row => [row.number, row.closed_at === null ? null : Date.parse(row.closed_at)]))),
    citations: once(() => {
      const texts = new Map<string, string>(), add = (who: string, text: string) => texts.set(who, `${texts.get(who) ?? ''}${text}\n`);
      // results/ is left out: those files are the measurements, and name the run that wrote them.
      const main = 'refs/heads/main', lines = read('git', gitArguments(['grep', '-I', '-z', '-E', 'nts-|nts/|[0-9a-f]{12}|[0-9]T[0-9]{6}', main, '--', '.', ':(exclude)results']));
      for (const [, who, text] of lines.matchAll(/^refs\/heads\/main:([^\0]*)\0([^\n]*)$/gm)) add(who!, text!);
      if (texts.size === 0) throw Error('main has no text to read');
      for (const row of issues()) add(`#${row.number}`, `${row.title}\n${row.body ?? ''}`);
      for (const row of github<{issue_url: string; body: string | null}>('issues/comments?', 'issue_url, body')) add(`#${basename(row.issue_url)}`, row.body ?? '');
      return texts;
    }),
    copied: once(() => new Set(readFileSync(join(cache, COPIES), 'utf8').split('\n').map(line => line.split('\t'))
      .filter(([path, copy]) => path && copy && existsSync(join(cache, copy))).map(([path]) => path!.replace(/\/$/, '')))),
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
