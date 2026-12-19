import {gitArguments} from "../gate/git-arguments/main.ts";
// The full check's systemd user units: the controller, one long-running
// service at low priority, with a supervisor entry that selects the controller's code;
// the hourly count and daily disk census, started by their own timers; and each part's records
// unit, the gate measurement unit and the nightly benchmarks' unit, which the controller starts itself
// (service.ts, background.ts) and so are not installed.
//
//   node tooling/full-check/unit.ts                  print the controller, count and census units
//   node tooling/full-check/unit.ts --install        make the controller tree and link its inputs, write the units, reload systemd
//   options: --nightly-at=03:00
//
// Then `systemctl --user enable --now nts-full-check` starts the controller,
// `systemctl --user enable --now nts-full-check-count.timer` the count, and
// `journalctl --user -u nts-full-check -f` follows the controller.
// `systemctl --user stop nts-full-check` stops it and every process it
// started in its cgroup. The measurement, records and benchmarks units run
// on and are adopted by name when it starts again: `systemctl --user stop
// nts-full-check-records-core` stops one. The schedule lives on the
// controller's ExecStart line: edit it with `--install` and new options, or
// `systemctl --user edit --full nts-full-check`.
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, isAbsolute, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import {FIXED_AMBIENT,hostEnvironment} from '../gate/host-environment.ts';
import { CPU_WEIGHT, oomScoreProperty, PRIORITY_ENV, RANK_SLICES, type OomHolder, type Priority } from "../gate/ranks.ts";
import { hostTool } from "../gate/toolchain.ts";
import { sharedCheckout } from "../landing/git.ts";
import { linkInputs } from "../landing/pool.ts";
import { DEFAULT_SCHEDULE, parseTimes, type Schedule } from "./schedule.ts";
import { layout as defaultLayout, type Layout, type Part } from "./state.ts";
import { DISK_CENSUS_UNIT } from "./layout.ts";
export { DISK_CENSUS_UNIT, MEASUREMENT_UNIT } from "./layout.ts";

export const UNIT = "nts-full-check";
/** The hourly count's service, and the timer of that name that starts it (service.ts --count). */
export const COUNT_UNIT = `${UNIT}-count`;
/** A part's records unit (service.ts): one name for each part, so a second cannot start while one runs. */
export const recordsUnitName = (part: Part) => `${UNIT}-records-${part}`;
/** The nightly benchmarks' unit (service.ts, bench.ts): one at a time. */
export const BENCH_UNIT = `${UNIT}-bench`;

/** The slice the full check's own units run in: its rank's (ranks.ts's RANK_SLICES). */
export const UNIT_SLICE = `Slice=${RANK_SLICES["full-check"]}`;

/** CPU weight follows the unit's rank, and its OOM adjustment the holder it
 * is: its rank's work, or the controller that supervises that work (ranks.ts's
 * OOM_SCORES). Every unit uses low I/O weight, excludes the measurement CPUs
 * and disables core dumps. */
export function lowPriority(cpus = "0-3 6-31", rank: Priority = "full-check", holder: OomHolder = rank): string[] {
  return ["Nice=19", `CPUWeight=${CPU_WEIGHT[rank]}`, "IOWeight=20", `CPUAffinity=${cpus}`, oomScoreProperty(holder), "LimitCORE=0"];
}

export type UnitOptions = { node: string; layout: Layout; schedule: Schedule; env: NodeJS.ProcessEnv };

/** A systemd unit-file value: quoted, with `%` (a specifier) and quotes escaped. */
const quote = (value: string) => `"${value.replaceAll("\\", "\\\\").replaceAll('"', '\\"').replaceAll("%", "%%")}"`;
/** An ExecStart argument, where `$` also expands a variable. */
const argument = (value: string) => quote(value).replaceAll("$", "$$$$");

const executable = (name: string, path: string) => {
  if (!isAbsolute(path)) throw new Error(`unit executable ${name} must be absolute: ${JSON.stringify(path)}`);
  return path;
};

/** The gate's host capabilities, as the controller and the count are given them. */
const environment = (env: NodeJS.ProcessEnv) =>
  Object.entries({ ...hostEnvironment(env), ...FIXED_AMBIENT }).filter(([, value]) => value).map(([name, value]) => `Environment=${quote(`${name}=${value}`)}`);

export function unitText(options: UnitOptions): string {
  const { layout, schedule } = options;
  const exec = [executable("node", options.node), join(layout.controller, "tooling/full-check/service.ts"), `--nightly-at=${schedule.nightly}`];
  return [
    "[Unit]",
    "Description=nts full check: the core on the newest main, the wide steps on verified",
    "After=default.target",
    "",
    "[Service]",
    "Type=simple",
    // A path, not a quoted word: systemd takes it as written, specifiers aside.
    `WorkingDirectory=${layout.controller.replaceAll("%", "%%")}`,
    `ExecStart=${exec.map(argument).join(" ")}`,
    "Restart=always",
    "RestartSec=60",
    UNIT_SLICE,
    // Its own processes are the controller's; the work it starts places itself at its rank.
    ...lowPriority(undefined, "full-check", "controller"),
    "KillMode=control-group",
    "TimeoutStopSec=120",
    ...environment(options.env),
    "",
    "[Install]",
    "WantedBy=default.target",
    "",
  ].join("\n");
}

/**
 * The hourly service holds the controller tree lock shared across upkeep
 * and count. Each upkeep owner's unit has its own shorter bound. The 30-minute
 * oneshot bound covers lock acquisition and both phases, so even a wedged
 * count ends before the next hourly activation.
 */
type TimedServiceOptions = Pick<UnitOptions, "node" | "layout" | "env"> & { flock: string };

function timedServiceText(options:TimedServiceOptions,description:string,entry:string,args:string[],limits:string[]):string {
  const { layout } = options;
  const exec = [executable("flock", options.flock), "--shared", layout.controllerLock, executable("node", options.node), join(layout.controller, "tooling/full-check", entry), ...args];
  return [
    "[Unit]",
    `Description=nts full check: ${description}`,
    "",
    "[Service]",
    "Type=oneshot",
    `WorkingDirectory=${layout.controller.replaceAll("%", "%%")}`,
    `ExecStart=${exec.map(argument).join(" ")}`,
    UNIT_SLICE,
    ...lowPriority(),
    ...limits,
    ...environment(options.env),
    "",
  ].join("\n");
}

export function countServiceText(options:TimedServiceOptions):string {
  return timedServiceText(options,"hourly pool upkeep followed by the count of branches, worktrees and ~/.cache","service.ts",["--count"],
    ["TimeoutStartSec=30min","KillMode=control-group"]);
}

export function diskCensusServiceText(options:TimedServiceOptions):string {
  return timedServiceText(options,"daily disk holder census","disk-census.ts",[options.layout.diskCensus],
    ["TimeoutStartSec=30min","IOSchedulingClass=idle","IOAccounting=yes",`Environment=${PRIORITY_ENV}=full-check`]);
}

/** The count's timer: hourly, and at once after an hour the machine was off or the timer stopped (Persistent). */
export function countTimerText(): string {
  return [
    "[Unit]",
    "Description=nts full check: the count, hourly",
    "",
    "[Timer]",
    "OnCalendar=hourly",
    "Persistent=true",
    `Unit=${COUNT_UNIT}.service`,
    "",
    "[Install]",
    "WantedBy=timers.target",
    "",
  ].join("\n");
}

export function diskCensusTimerText(schedule:Schedule):string {
  const [hour,minutes]=schedule.nightly.split(':');
  const earlier=String((Number(hour)+23)%24).padStart(2,'0');
  return [
    "[Unit]",
    "Description=nts full check: disk holder census, daily",
    "",
    "[Timer]",
    `OnCalendar=*-*-* ${earlier}:${minutes}:00 ${FIXED_AMBIENT.TZ}`,
    `Unit=${DISK_CENSUS_UNIT}.service`,
    "",
    "[Install]",
    "WantedBy=timers.target",
    "",
  ].join("\n");
}

export function parseUnitOptions(argv: readonly string[]): { install: boolean; schedule: Schedule } {
  const schedule = { ...DEFAULT_SCHEDULE };
  let install = false;
  for (const arg of argv) {
    if (arg === "--install") install = true;
    else if (arg.startsWith("--nightly-at=")) {
      const [nightly, ...rest] = parseTimes(arg.slice(13));
      if (!nightly || rest.length) throw new Error("--nightly-at takes one time of day");
      schedule.nightly = nightly;
    } else throw new Error(`unknown argument ${arg}; usage: unit.ts [--install] [--nightly-at=HH:MM]`);
  }
  return { install, schedule };
}

function run(command: string, args: string[], cwd: string): string {
  const r = spawnSync(command, args, { cwd, encoding: "utf8" });
  if (r.error || r.status !== 0) throw new Error(`${command} ${args.join(" ")}: ${r.error?.message ?? r.stderr.trim()}`);
  return r.stdout.trim();
}

if (process.argv[1] && pathToFileURL(resolve(process.argv[1])).href === import.meta.url) {
  try {
    const options = parseUnitOptions(process.argv.slice(2));
    const layout = defaultLayout(), unitOptions = { node: process.execPath, flock: hostTool("flock", process.env), layout, schedule: options.schedule, env: process.env };
    const files: [string, string][] = [
      [`${UNIT}.service`, unitText(unitOptions)], [`${COUNT_UNIT}.service`, countServiceText(unitOptions)], [`${COUNT_UNIT}.timer`, countTimerText()],
      [`${DISK_CENSUS_UNIT}.service`, diskCensusServiceText(unitOptions)], [`${DISK_CENSUS_UNIT}.timer`, diskCensusTimerText(options.schedule)],
    ];
    if (!options.install) process.stdout.write(files.map(([name, text]) => `# ${name}\n${text}`).join("\n"));
    else {
      const root = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
      if (!existsSync(join(layout.controller, ".git"))) {
        const start = spawnSync("git",gitArguments( ["rev-parse", "--verify", "--quiet", "refs/heads/verified"]), { cwd: root }).status === 0 ? "verified" : "main";
        mkdirSync(layout.home, { recursive: true });
        run("git",gitArguments( ["worktree", "add", "--detach", "-q", layout.controller, start]), root);
        console.log(`controller tree: ${layout.controller} at ${start}`);
      }
      // The service launches gates from this tree, so it has the inputs no
      // commit carries (inputs.sh), made again on every install.
      linkInputs(sharedCheckout(root))(layout.controller);
      const dir = join(homedir(), ".config/systemd/user");
      mkdirSync(dir, { recursive: true });
      for (const [name, text] of files) writeFileSync(join(dir, name), text);
      run("systemctl", ["--user", "daemon-reload"], root);
      console.log([
        `wrote ${files.map(([name]) => join(dir, name)).join(", ")}`,
        `start the controller: systemctl --user enable --now ${UNIT}`,
        `start the hourly count: systemctl --user enable --now ${COUNT_UNIT}.timer`,
        `start the daily disk census: systemctl --user enable --now ${DISK_CENSUS_UNIT}.timer`,
        `follow the controller: journalctl --user -u ${UNIT} -f`,
      ].join("\n"));
    }
  } catch (error) {
    console.error(`unit: ${error instanceof Error ? error.message : String(error)}`);
    process.exitCode = 1;
  }
}
