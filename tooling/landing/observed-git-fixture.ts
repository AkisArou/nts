import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { basename, dirname, join } from "node:path";
import type { Git, GitResult, Rebased, Worktree } from "./git.ts";
import { missingCall } from "./run-observations-fixture.ts";
import { observedFiles } from "./observed-files-fixture.ts";

type Snapshot = { id: string; tree: string; parent: string | null; message: string; files: Map<string, string> };
type Checkout = Worktree & { movedAt: number };
type Files = ReturnType<typeof observedFiles>;

const hash = (text: string) => createHash("sha1").update(text).digest("hex");
const success = (stdout = ""): GitResult => ({ status: 0, stdout, stderr: "" });
const failure = (stderr = "", status = 1): GitResult => ({ status, stdout: "", stderr });
const mainRef = "refs/heads/main";
const branchRef = (branch: string) => "refs/heads/" + branch;

export function observedGit(dir: string, files: Files, clock: () => number) {
  const root = join(dir, "repo"), origin = join(dir, "origin");
  const refs = new Map<string, string>(), remote = new Map<string, string>(), commits = new Map<string, Snapshot>();
  const checkouts = new Map<string, Checkout>();
  let sequence = 0;
  let pushAllowed = true;
  const snapshot = (id: string) => {
    const row = commits.get(id);
    if (!row) return missingCall("unknown Git commit " + id);
    return row;
  };
  const create = (parent: string | null, message: string, contents: Map<string, string>) => {
    const tree = hash(JSON.stringify([...contents].sort()));
    const id = hash(JSON.stringify([++sequence, parent, message, tree]));
    commits.set(id, { id, tree, parent, message, files: contents });
    return id;
  };
  const starting = create(null, "base", new Map([[".gitignore", "target/\n"], ["src/base.txt", "base\n"]]));
  refs.set(mainRef, starting);
  remote.set(mainRef, starting);
  const changes = (from: string, to: string) => {
    const before = snapshot(from).files, after = snapshot(to).files;
    return [...new Set([...before.keys(), ...after.keys()])].filter(path => before.get(path) !== after.get(path)).sort();
  };
  const gitDir = (path: string) => join(root, ".git/worktrees", basename(path));
  const checkout = (path: string, head: string, branch: string | null, force = false) => {
    const before = checkouts.get(path);
    files.mkdirSync(path, { recursive: true });
    if (!before) files.writeFileSync(join(path, ".git"), `gitdir: ${gitDir(path)}\n`);
    const old = before ? snapshot(before.head).files : new Map();
    const next = snapshot(head).files;
    const affected = force ? new Set([...old.keys(), ...next.keys()]) : new Set([...old.keys(), ...next.keys()].filter(name => old.get(name) !== next.get(name)));
    for (const name of affected) {
      const target = join(path, name);
      const text = next.get(name);
      if (text === undefined) files.rmSync(target, { force: true });
      else { files.mkdirSync(dirname(target), { recursive: true }); files.writeFileSync(target, text); }
    }
    checkouts.set(path, { path, head, branch, movedAt: clock() });
    if (branch) refs.set(branchRef(branch), head);
  };
  checkout(root, starting, "main");
  const resolve = (ref: string, cwd = root): string | undefined => {
    const parent = /^(.*?)(?:\^|~1)$/.exec(ref);
    if (parent) {
      const selected = resolve(parent[1]!, cwd);
      return selected ? snapshot(selected).parent ?? undefined : undefined;
    }
    if (ref === "HEAD") return checkouts.get(cwd)?.head;
    if (cwd === origin) return remote.get(ref) ?? remote.get(branchRef(ref));
    return refs.get(ref) ?? refs.get(branchRef(ref)) ?? (commits.has(ref) ? ref : undefined);
  };
  const must = (ref: string, cwd = root) => resolve(ref, cwd) ?? missingCall(`Git ref ${ref} in ${cwd}`);
  const line = (id: string) => {
    const ancestors: string[] = [];
    for (let cursor: string | null = id; cursor; cursor = snapshot(cursor).parent) ancestors.push(cursor);
    return ancestors;
  };
  const ancestor = (base: string, tip: string) => line(must(tip)).includes(must(base));
  const range = (base: string, tip: string) => {
    const old = new Set(line(must(base)));
    return line(must(tip)).filter(id => !old.has(id)).reverse();
  };
  const ignore = (name: string) => /^(?:\.git(?:\/|$)|target\/|third_party\/|node_modules\/)/.test(name);
  const dirty = (path: string, ignored = false) => {
    const row = checkouts.get(path)!;
    const committed = snapshot(row.head).files;
    const working = new Map(files.under(path).filter(([, value]) => value.kind === "file").map(([name]) =>
      [name.slice(path.length + 1), files.readFileSync(name, "utf8")]));
    return [...new Set([...committed.keys(), ...working.keys()])].sort().flatMap(name => {
      if (ignore(name) && !committed.has(name)) return ignored && name !== ".git" ? ["!! " + name] : [];
      if (committed.get(name) === working.get(name)) return [];
      return [(committed.has(name) ? working.has(name) ? " M " : " D " : "?? ") + name];
    });
  };
  const command = (args: readonly string[], cwd = root, _env: NodeJS.ProcessEnv = {}, input?: string): GitResult => {
    const [verb, ...flags] = args;
    const last = flags.at(-1)!;
    switch (verb) {
      case "rev-parse": {
        if (flags.includes("--git-path")) return success(join(cwd, ".git"));
        if (flags.includes("--abbrev-ref")) return success(checkouts.get(cwd)?.branch ?? "HEAD");
        const query = /^(.*?)(?:\^\{(tree|commit)\})?$/.exec(last)!;
        const value = resolve(query[1]!, cwd);
        return value ? success(query[2] === "tree" ? snapshot(value).tree : value) : failure(flags.includes("--quiet") ? "" : "unknown ref");
      }
      case "merge-base": return flags[0] === "--is-ancestor" ? ancestor(flags[1]!, last) ? success() : failure() : missingCall("Git " + args.join(" "));
      case "cat-file": return resolve(last.replace(/\^\{commit\}$/, ""), cwd) ? success() : failure();
      case "diff": return success(changes(flags.at(-2)!, last).map(path => path + "\0").join(""));
      case "reflog": return success(`HEAD@{${Math.floor(checkouts.get(cwd)!.movedAt / 1000)}}`);
      case "status": return success(dirty(cwd, flags.includes("--ignored")).join("\n"));
      case "for-each-ref": {
        const format = flags.find(arg => arg.startsWith("--format="))!;
        return success([...refs].filter(([name]) => name.startsWith(last)).sort().map(([name, id]) =>
          format.slice(9).replace("%(refname)", name).replace("%(objectname)", id)
            .replace("%(ahead-behind:refs/heads/main)", () => `${range(mainRef, id).length} ${range(id, mainRef).length}`)).join("\n"));
      }
      case "update-ref": {
        const [first, second, third] = flags;
        if (first === "-d" && second?.startsWith("refs/")
          && (flags.length === 2 || (flags.length === 3 && /^[0-9a-f]{40}$/.test(third!)))) {
          if (third !== undefined && refs.get(second) !== third) return failure(`unexpected old value for ${second}`);
          refs.delete(second);
          return success();
        }
        if (flags.length === 2 && first?.startsWith("refs/") && second !== undefined && /^[0-9a-f]{40}$/.test(second)) {
          refs.set(first, second);
          return success();
        }
        return missingCall("Git " + args.join(" "));
      }
      case "rev-list": {
        const [base, tip] = last.split(flags.includes("--left-right") ? "..." : "..") as [string, string];
        return success(flags.includes("--left-right") ? `${range(tip, base).length}\t${range(base, tip).length}` : range(base, tip).join("\n"));
      }
      case "worktree":
        if (flags[0] === "add") {
          const detached = flags.includes("--detach");
          const path = flags.at(-2)!;
          checkout(path, must(last), detached ? null : last);
        } else if (flags[0] === "list") {
          const nul = flags.includes("-z");
          return success([...checkouts.values()].map(row => [`worktree ${row.path}`, `HEAD ${row.head}`, row.branch ? "branch " + branchRef(row.branch) : "detached"]
            .join(nul ? "\0" : "\n")).join(nul ? "\0\0" : "\n\n") + (nul ? "\0\0" : ""));
        } else if (flags[0] === "remove") {
          checkouts.delete(last); files.rmSync(last, { recursive: true, force: true });
        } else missingCall("Git " + args.join(" "));
        return success();
      case "switch":
      case "checkout": {
        const detached = flags.includes("--detach"), createAt = flags.indexOf("-c");
        const branch = detached ? null : createAt < 0 ? last : flags[createAt + 1]!;
        const ref = createAt < 0 || last !== branch ? last : "HEAD";
        checkout(cwd, must(ref, cwd), branch, flags.includes("--force"));
        return success();
      }
      case "read-tree":
        if (flags.length === 3 && flags[0] === "--reset" && flags[1] === "-u" && must(last, cwd) === checkouts.get(cwd)?.head) return success();
        return missingCall("Git " + args.join(" "));
      case "clean":
        for (const row of dirty(cwd)) if (row.startsWith("?? ")) files.rmSync(join(cwd, row.slice(3)), { force: true });
        return success();
      case "branch":
        if (flags[0] === "--show-current") return success(checkouts.get(cwd)?.branch ?? "");
        if (flags[0] === "--list") return success(refs.has(branchRef(last)) ? last : "");
        if (flags.includes("-D") || flags.includes("-d")) {
          if ([...checkouts.values()].some(tree => tree.branch === last)) return failure("branch used by worktree");
          refs.delete(branchRef(last)); return success();
        }
        refs.set(branchRef(flags[0]!), must(last, cwd)); return success();
      case "merge":
        if (!ancestor(mainRef, last)) return failure("not a fast-forward");
        checkout(root, must(last), "main"); return success();
      case "push":
        if (!pushAllowed) return failure("fatal: push refused");
        if (last.includes(":")) {
          const [source, destination] = last.split(":") as [string, string];
          if (!source) remote.delete(destination);
          else remote.set(destination, must(source));
        } else remote.set(branchRef(last), must(last, cwd));
        return success();
      case "ls-remote": {
        const ref = last.startsWith("refs/") ? last : branchRef(last), value = remote.get(ref);
        return success(value ? `${value}\t${ref}` : "");
      }
      case "log": {
        const format = flags.find(arg => arg.startsWith("--format="));
        if (last.includes("..")) {
          const [base, tip] = last.split("..") as [string, string];
          return success(range(base, tip).map(id => snapshot(id).message).join("\n"));
        }
        const row = snapshot(must(last, cwd));
        if (format === "--format=%T%x00%P%x00%an%x00%ae%x00%ad") return success([row.tree, row.parent, "Author", "a@a", "0 +0000"].join("\0"));
        return success(row.message);
      }
      case "commit-tree": {
        const parentAt = flags.indexOf("-p"), parent = flags[parentAt + 1]!;
        const treeId = flags.find(flag => /^[0-9a-f]{40}$/.test(flag) && [...commits.values()].some(row => row.tree === flag));
        const tree = [...commits.values()].find(row => row.tree === treeId) ?? (last.endsWith("^{tree}") ? snapshot(must(last.slice(0, -7))) : undefined);
        assert.ok(tree);
        return success(create(parent, (input ?? flags[flags.indexOf("-m") + 1]!).trimEnd(), new Map(tree.files)));
      }
      case "remote":
        if (flags[0] === "get-url") return success(origin);
        assert.equal(flags[0], "set-url"); pushAllowed = last === origin; return success();
      default: return missingCall("Git " + args.join(" "));
    }
  };
  const git: Git = { root, env: {}, observe: command };
  const run = (args: readonly string[], cwd = root) => {
    const result = command(args, cwd);
    assert.equal(result.status, 0, "Git " + args.join(" ") + ": " + result.stderr);
    return result.stdout.trim();
  };
  const commit = (edits: Record<string, string | null>, message: string, cwd = root) => {
    const row = checkouts.get(cwd)!;
    const contents = new Map(snapshot(row.head).files);
    for (const [path, text] of Object.entries(edits)) if (text === null) contents.delete(path); else contents.set(path, text);
    const id = create(row.head, message, contents);
    checkout(cwd, id, row.branch);
    return id;
  };
  const rebase = (base: string, sha: string, omit: (commit: Snapshot, path: string, tip: string) => string | undefined = () => undefined): Rebased => {
    let tip = base;
    const pending: string[] = [];
    let count = 0;
    let dropped = 0;
    const commits = range(base, sha);
    for (const id of commits) {
      const row = snapshot(id), parent = row.parent!;
      const original = changes(parent, id);
      const edits = original.filter(path => {
        const fixture = omit(row, path, tip);
        if (fixture) pending.push(fixture);
        return !fixture;
      });
      const conflicts = edits.filter(path => snapshot(parent).files.get(path) !== snapshot(tip).files.get(path) && row.files.get(path) !== snapshot(tip).files.get(path));
      if (conflicts.length) return { conflict: id, files: conflicts };
      if (!edits.length) {
        if (original.length) dropped++;
        continue;
      }
      if (parent === tip && edits.length === original.length) { tip = id; continue; }
      const merged = new Map(snapshot(tip).files);
      for (const path of edits) { const text = row.files.get(path); if (text === undefined) merged.delete(path); else merged.set(path, text); }
      tip = create(tip, row.message, merged); count++;
    }
    return { tip, replayed: count, skipped: 0, ...(pending.length ? { leftPending: pending } : {}),
      ...(dropped > 0 && dropped === commits.length ? { allOracleEditsDropped: true } : {}) };
  };
  return { root, origin, git: run, gitView: git, command, commit, create, snapshot, resolve, checkout, checkouts, gitDir, ancestor, dirty,
    refs, remote, changes, main: () => must(mainRef), rebase, starting,
    pushAllowed: (allowed: boolean) => { pushAllowed = allowed; } };
}
