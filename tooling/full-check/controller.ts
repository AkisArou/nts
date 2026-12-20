// The installed entry selects code. Only the selected child runs the check.
import {spawn, spawnSync} from "node:child_process";
import {existsSync, readFileSync} from "node:fs";
import {basename, dirname, join, relative} from "node:path";
import {fileURLToPath} from "node:url";
import {nodePin} from "../bootstrap/node.ts";
import {prepareCommandExec, registerCommandCloser} from "../differential/command-entry/main.ts";
import {GateResource} from "../gate/gate-resource.ts";
import {hostObservations} from "../gate/host-observations.ts";
import {versionedRecord} from "../gate/state-file.ts";
import {assertStateVersion} from "../gate/state-version.ts";
import {nodeToolchain} from "../gate/toolchain.ts";
import {sharedCheckout} from "../landing/git.ts";
import {prepareTree} from "../landing/service.ts";
import {Git} from "./git.ts";
import type {Layout} from "./layout.ts";

export const CONTROLLER_FAILURES = 3;
export const STABLE_MS = 5 * 60_000;
const STARTUP_MS = 2 * 60_000;
const POLL_MS = 5_000;
const MAX_HOLD_MS = 60_000;
const entry = fileURLToPath(new URL("./service.ts", import.meta.url));
const supervisor = relative(fileURLToPath(new URL("../..", import.meta.url)), fileURLToPath(import.meta.url));
const stateSource = relative(fileURLToPath(new URL("../..", import.meta.url)), fileURLToPath(new URL("./state.ts", import.meta.url)));
const entryIn = (tree: string) => join(tree, relative(fileURLToPath(new URL("../..", import.meta.url)), entry));

type Refs = {main: string; verified: string | null};
type StateHeader = {version: number | null} | {error: string};
export type ControllerSelection = {
  version: 1;
  main: string;
  rescue: string | null;
  failures: number;
  reason: string | null;
  commit: string | null;
  ready: boolean;
  stable: boolean;
  rejected: readonly string[];
  prepared?: string;
  handoff?: {target: string; since: string};
  hold?: {mainReason: string | null};
};

export function readControllerSelection(file: string): ControllerSelection | null {
  let value: ControllerSelection;
  try { value = JSON.parse(readFileSync(file, "utf8")); }
  catch (error) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return null;
    throw error;
  }
  assertStateVersion(value, 1, file);
  if (value?.version !== 1) throw Error(`${file}: invalid controller selection`);
  return value;
}

export function admitController(layout: Layout, root: string, git: Git, connected: boolean) {
  const selected = root === layout.controllerRun && connected ? readControllerSelection(layout.controllerReceipt) : null;
  if (!selected?.commit || selected.commit !== git.commit("HEAD") || selected.main !== git.commit("refs/heads/main"))
    throw Error("the full-check controller must be started by its installed supervisor from the selected accepted revision");
  return {...selected, commit: selected.commit};
}

export function selectController(refs: Refs, previous: ControllerSelection | null): ControllerSelection {
  const {main, verified} = refs;
  const state = previous?.main === main ? previous : {
    version: 1 as const, main, rescue: previous?.rescue ?? null, failures: 0, reason: null,
    commit: null, ready: false, stable: false, rejected: previous?.rejected ?? [],
  };
  // A working fallback can advance verified onto main even when main's service
  // fails to start. Keep the last usable verified source in that case.
  const usable = (sha: string | null) => sha && sha !== main && !state.rejected.includes(sha) ? sha : null;
  const rescue = usable(verified) ?? usable(state.rescue);
  return {...state, rescue, commit: state.failures >= CONTROLLER_FAILURES ? rescue : main};
}

function recordFailure(state: ControllerSelection, reason: string): ControllerSelection {
  const failures = Math.min(state.failures + 1, CONTROLLER_FAILURES);
  return {...state, ready: false, stable: false, failures, reason,
    commit: failures === CONTROLLER_FAILURES ? null : state.commit,
    rejected: failures === CONTROLLER_FAILURES ? [...new Set([...state.rejected, state.main])] : state.rejected};
}

type Running = {closed: Promise<string>; ready: () => number | null; handoff?: (target: string) => Promise<boolean>;
  stop: () => void; poll: () => Promise<string | null>};

/** One child outlives a launch call. A new start is refused until its close event. */
export function controllerChild(now: () => number) {
  let running: Running | null = null;
  return {
    start(node: string, entry: string, args: readonly string[], cwd: string, env: NodeJS.ProcessEnv,
      legacyReady?: (pid: number) => boolean): Running {
      if (running) throw Error("a full-check controller child is already alive");
      const child = spawn(node, [entry, ...args], {cwd, env, stdio: ["ignore", "inherit", "inherit", "ipc"]});
      let error: string | null = null, ready: number | null = null, result: string | null = null;
      let wake: ((result: string) => void) | undefined, stopTimer: ReturnType<typeof setTimeout> | undefined;
      child.on("error", issue => { error = issue.message; });
      child.on("message", message => { if (message === "ready") ready ??= now(); });
      const closed = new Promise<string>(resolve => child.once("close", (code, signal) => {
        if (stopTimer) clearTimeout(stopTimer);
        running = null;
        result = error ?? (signal ? `signal ${signal}` : `exit ${code}`);
        wake?.(result);
        resolve(result);
      }));
      return running = {
        closed,
        ...(!legacyReady && {handoff: (target: string) => new Promise<boolean>(resolve => {
          if (child.connected) child.send({handoff: target}, error => resolve(error === null));
          else resolve(false);
        })}),
        ready: () => {
          if (ready === null && child.pid && legacyReady?.(child.pid)) ready = now();
          return ready;
        },
        stop: () => {
          if (result !== null || stopTimer) return;
          child.kill("SIGTERM");
          stopTimer = setTimeout(() => child.kill("SIGKILL"), STARTUP_MS);
        },
        poll: () => result !== null ? Promise.resolve(result) : new Promise(resolve => {
          const timer = setTimeout(() => { wake = undefined; resolve(null); }, POLL_MS);
          wake = why => { clearTimeout(timer); wake = undefined; resolve(why); };
        }),
      };
    },
  };
}

type SupervisorEffects = {
  refs: () => Refs;
  stateHeader: () => StateHeader;
  supportedStateVersion: (commit: string) => number | null;
  update: (target: string) => boolean;
  updateTarget: (state: ControllerSelection, refs: Refs) => string | null;
  lockTree: () => (() => void) | null;
  needsCheckout: (commit: string) => boolean;
  prepare: (commit: string) => void;
  start: () => Running;
  save: (selection: ControllerSelection) => void;
  now: () => number;
  wallNow: () => number;
  wait: (milliseconds?: number) => Promise<void>;
  log: (line: string) => void;
  stopping: () => boolean;
};

export function supportedStateVersion(git: Git, commit: string): number | null {
  const blob = git.try(["cat-file", "blob", `${commit}:${stateSource}`]);
  if (blob.status !== 0) return null;
  const declarations = [...blob.stdout.matchAll(/^(?:export )?const STATE_VERSION = ([1-9][0-9]*);\r?$/gm)];
  // The v2 reader used a literal guard before it had a version declaration.
  const literalGuards = [...blob.stdout.matchAll(/^  assertStateVersion\(value,([1-9][0-9]*),source\);\r?$/gm)];
  const version = Number((declarations[0] ?? literalGuards[0])?.[1]);
  return declarations.length + literalGuards.length === 1 && Number.isSafeInteger(version) ? version : null;
}

export function readStateHeader(file: string): number | null {
  // Match readState's lookup order, including its import of state written before v2.
  const sources = basename(file) === "state-v2.json" ? [file, join(dirname(file), "state.json")] : [file];
  for (const source of sources) {
    let body: string;
    try { body = readFileSync(source, "utf8"); }
    catch (error) {
      if ((error as NodeJS.ErrnoException).code === "ENOENT") continue;
      throw error;
    }
    const version: unknown = JSON.parse(body)?.version;
    if (typeof version !== "number" || !Number.isSafeInteger(version) || version < 1)
      throw Error(`${source}: invalid state version ${String(version)}`);
    return version;
  }
  return null;
}

function incompatible(fx: SupervisorEffects, commit: string, header: StateHeader): string | null {
  if ("error" in header) return `cannot read the full-check state header: ${header.error}`;
  const supported = fx.supportedStateVersion(commit);
  if (supported === null) return "has unknown state schema capability (no unique state version declaration or reader guard)";
  if (header.version !== null && header.version > supported)
    return `cannot read persisted state v${header.version} (supports through v${supported})`;
  return null;
}

function compatibleUpdate(fx: SupervisorEffects, state: ControllerSelection, refs: Refs, header?: StateHeader): string | null {
  const target = fx.updateTarget(state, refs);
  return target && !incompatible(fx, target, header ?? fx.stateHeader()) ? target : null;
}

export async function followMain(fx: SupervisorEffects, state: ControllerSelection | null): Promise<boolean> {
  let unlock: (() => void) | null = null;
  let lastHoldReason = state?.hold ? state.reason : null;
  let backoff: {key: string; delay: number} | null = null;
  const waitAfterAttempt = (selection: ControllerSelection, refs: Refs, header?: StateHeader) => {
    if (!selection.hold) return fx.wait();
    header ??= fx.stateHeader();
    const key = JSON.stringify([refs.main, refs.verified, header]);
    const delay = backoff?.key === key ? Math.min(backoff.delay * 2, MAX_HOLD_MS) : 2 * POLL_MS;
    backoff = {key, delay};
    return fx.wait(delay);
  };

  function holdFallback(selection: ControllerSelection, why: string): ControllerSelection {
    const mainReason = selection.hold ? selection.hold.mainReason : selection.reason;
    const fallback = selection.commit ? `verified fallback ${selection.commit} ${why}` : "verified fallback unavailable";
    const reason = `held: main ${selection.main} ${mainReason ?? "unavailable"}; ${fallback}`;
    if (reason !== lastHoldReason) fx.log(reason);
    lastHoldReason = reason;
    const held = {...selection, ready: false, commit: null, reason, hold: {mainReason}, handoff: undefined};
    fx.save(held);
    return held;
  }

  function controllerFailed(selection: ControllerSelection, reason: string, beforeReady: boolean): ControllerSelection {
    const onMain = selection.commit === selection.main;
    if (!onMain && beforeReady) return holdFallback(selection, reason);
    fx.log(`controller ${selection.commit}: ${reason}`);
    const failed = onMain ? recordFailure(selection, reason) : {...selection, ready: false};
    if (onMain && failed.failures === CONTROLLER_FAILURES) {
      const current = fx.refs();
      if (current.main === failed.main) {
        const fallback = selectController(current, failed);
        const refusal = fallback.commit ? incompatible(fx, fallback.commit, fx.stateHeader()) : "";
        if (refusal !== null) return holdFallback(fallback, refusal);
        failed.rescue = fallback.rescue;
      }
    }
    fx.save(failed);
    return failed;
  }

  try {
    supervise: while (!fx.stopping()) {
      const refs = fx.refs();
      state = {...selectController(refs, state), ready: false};
      let child: Running | undefined;
      const {commit} = state;
      const header = state.failures >= CONTROLLER_FAILURES ? fx.stateHeader() : undefined;
      if (!header) {
        backoff = null;
        lastHoldReason = null;
      }
      const update = compatibleUpdate(fx, state, refs, header);
      const refusal = header && commit ? incompatible(fx, commit, header) : null;
      const checkout = commit && !refusal && fx.needsCheckout(commit);
      if (update || checkout) unlock ??= fx.lockTree();
      if (checkout && !unlock) { await fx.wait(); continue; }
      try {
        if (update && unlock && fx.update(update)) return true;
        delete state.handoff;
        if (refusal || !commit) state = holdFallback(state, refusal ?? "");
        else {
          try {
            fx.prepare(commit);
            if (fx.refs().main !== state.main || fx.stopping()) continue;
            if (state.hold) state = {...state, reason: state.hold.mainReason, hold: undefined};
            fx.save(state);
            child = fx.start();
          } catch (error) {
            state = controllerFailed(state, `failed to start: ${String(error)}`, true);
          }
        }
      } finally { unlock?.(); unlock = null; }
      if (!child) {
        await waitAfterAttempt(state, refs, header);
        continue;
      }

      const start = fx.now();
      let stable = false;
      for (;;) {
        const exit = await child.poll();
        if (fx.stopping()) return false;
        const current = fx.refs();
        const update = compatibleUpdate(fx, state, current);
        const next = selectController(current, state);
        const target: string | null = current.main !== state.main ? current.main : update;
        if (target && state.handoff?.target !== target) {
          const since: string = state.handoff?.since ?? new Date(fx.wallNow()).toISOString();
          state = {...state, handoff: {target, since}};
          fx.save(state);
        }
        const ready = child.ready();
        if (ready !== null) {
          backoff = null;
          lastHoldReason = null;
        }
        if (exit === null && target && ready !== null && child.handoff) {
          const needsLock = update || (next.commit && fx.needsCheckout(next.commit));
          if (!needsLock || (unlock = fx.lockTree())) {
            if (await child.handoff(target)) {
              await child.closed;
              continue supervise;
            }
            unlock?.(); unlock = null;
          }
        }
        if (!stable && ready !== null && fx.now() - ready >= STABLE_MS) {
          stable = true;
          if (commit === state.main) state = {...state, failures: 0, reason: null, stable: true};
          fx.save(state);
        }
        if (exit !== null) {
          if (child.handoff || exit !== "exit 0" || (header && ready === null))
            state = controllerFailed(state, `${ready === null ? "failed to start" : "crashed"}: ${exit}`, ready === null);
          break;
        }
        if (ready === null && fx.now() - start >= STARTUP_MS) {
          child.stop();
          await child.closed;
          state = controllerFailed(state, "failed to start: readiness timed out", true);
          break;
        }
        if (!state.ready && ready !== null) fx.save(state = {...state, ready: true});
      }
      await waitAfterAttempt(state, refs, header);
    }
    return false;
  }
  finally { unlock?.(); }
}

export function newerSupervisor(git: Git, verified: string | null, blocked: readonly string[]): string | null {
  const head = git.commit("HEAD");
  if (!head || !verified || verified === head || blocked.includes(verified) || !git.isAncestor(head, verified)) return null;
  return git.ok(["cat-file", "-e", `${verified}:${supervisor}`]) ? verified : null;
}

/** Reuse the sole measurement source slot after its previous unit releases it. */
export function prepareMeasurementCode(repo: string, tree: string, commit: string, env?: NodeJS.ProcessEnv): void {
  const alone = GateResource.tryAcquire(`${tree}.lock`);
  if (!alone) throw Error(`measurement code tree is in use: ${tree}`);
  try { prepareTree(repo, tree, commit, env); }
  finally { alone.close(); }
}

export async function runSupervisor(layout: Layout, root: string, args: readonly string[], log: (line: string) => void): Promise<void> {
  const git = new Git(root), checkout = sharedCheckout(root), {now, wallNow} = hostObservations(process.env);
  const child = controllerChild(now);
  const alone = GateResource.tryAcquire(layout.controllerReceipt + ".owner");
  if (!alone) throw Error("the full-check supervisor is already running");
  let running: Running | undefined, stopping = false, refused: string | null = null;
  let released = false;
  let command: ReturnType<typeof nodeToolchain> | undefined;
  let prepared: string | undefined, legacy = false;
  async function drain(): Promise<void> {
    try { if (running) { running.stop(); await running.closed; } }
    finally { if (!released) { released = true; alone!.close(); } }
  }
  const unregister = registerCommandCloser("full-check supervisor", {
    cancel: () => { stopping = true; running?.stop(); },
    close: drain,
  });
  const refs = (): Refs => {
    const main = git.commit("refs/heads/main");
    if (!main) throw Error("full-check supervisor cannot resolve refs/heads/main");
    return {main, verified: git.commit("refs/heads/verified")};
  };
  const fx: SupervisorEffects = {
    refs,
    stateHeader: () => {
      try { return {version: readStateHeader(layout.state)}; }
      catch (error) { return {error: String(error)}; }
    },
    supportedStateVersion: commit => supportedStateVersion(git, commit),
    updateTarget: (state, current) => {
      const verified = current.verified;
      if (verified === refused || (verified === state.main && !state.stable)) return null;
      return newerSupervisor(git, verified, state.rejected);
    },
    update(commit) {
      const head = git.commit("HEAD")!;
      try { prepareTree(checkout, root, commit); return true; }
      catch (error) {
        refused = commit;
        prepareTree(checkout, root, head);
        log(`cannot update the full-check supervisor to ${commit}: ${String(error)}`);
        return false;
      }
    },
    lockTree: () => {
      const lock = GateResource.tryAcquire(layout.controllerLock);
      return lock ? () => lock.close() : null;
    },
    needsCheckout: commit => commit !== prepared,
    prepare(commit) {
      if (commit !== prepared) {
        prepared = undefined;
        prepareTree(checkout, layout.controllerRun, commit);
        prepared = commit;
      }
      legacy = !git.ok(["cat-file", "-e", `${commit}:${supervisor}`]);
      command = nodeToolchain(nodePin(layout.controllerRun), process.env);
    },
    start() {
      const legacyReady = legacy ? (pid: number) => {
        try { return Number(readFileSync(join(layout.lock, "pid"), "utf8")) === pid; }
        catch (error) { if ((error as NodeJS.ErrnoException).code === "ENOENT") return false; throw error; }
      } : undefined;
      const controllerArgs = legacy ? [...args, "--once"] : args;
      const started = child.start(command!.node, entryIn(layout.controllerRun), controllerArgs, layout.controllerRun, command!.env, legacyReady);
      running = started;
      void started.closed.then(() => { if (running === started) running = undefined; });
      return started;
    },
    save: selection => versionedRecord(layout.controllerReceipt, 1, {...selection, prepared}),
    now, wallNow, wait: (milliseconds = POLL_MS) => new Promise(resolve => setTimeout(resolve, milliseconds)), log, stopping: () => stopping,
  };
  let update: boolean;
  try {
    const previous = readControllerSelection(layout.controllerReceipt);
    if (previous?.prepared && existsSync(join(layout.controllerRun, ".git")) &&
        new Git(layout.controllerRun).commit("HEAD") === previous.prepared) prepared = previous.prepared;
    update = await followMain(fx, previous);
  } finally {
    await drain();
    unregister();
  }
  if (update && !stopping && process.execve) {
    const selected = nodeToolchain(nodePin(root), process.env);
    prepareCommandExec();
    process.execve(selected.node, [selected.node, entryIn(root), ...args], selected.env);
  }
}

/** The count's installed unit already holds the controller-tree lock shared. */
export function countWithController(layout: Layout, args: readonly string[] = ["--count"]): number | null {
  const state = readControllerSelection(layout.controllerReceipt);
  if (!state?.ready || !state.commit) return null;
  const git = new Git(layout.controllerRun);
  if (git.commit("HEAD") !== state.commit) return null;
  // A verified fallback from before the split only understands --count.
  if (args[0] !== "--count" && !git.ok(["cat-file", "-e", `${state.commit}:tooling/full-check/hourly-count.ts`])) return null;
  const {node, env} = nodeToolchain(nodePin(layout.controllerRun), process.env);
  const count = spawnSync(node, [entryIn(layout.controllerRun), ...args], {cwd: layout.controllerRun, env, stdio: "inherit"});
  if (count.error || count.status === null) throw Error(`hourly count: ${count.error?.message ?? count.signal}`);
  return count.status;
}
