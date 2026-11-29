import {gateFixtureMemory,writeGateFixtureScript} from '../gate/fixed-members-fixture.ts';
import {declareOwnMembers} from '../gate/test-cgroup-members.ts';
import {fixtureToolingSlice} from '../gate/tooling-slice-fixture.ts';
import {gitArguments} from "../gate/git-arguments/main.ts";
import {fixtureEnvironment} from "../gate/test-environment.ts";
// Running a landing's steps: the build first, the rest through the gate's own
// runner, both admitted by the memory ledger.
//
// The tree is a fixture whose tooling/gate holds the real run.mjs and step
// table beside a stand-in all.sh: each step does what a file in the fixture's
// controls says (pass, fail, pressure once, pending lines, or `exec <command>`,
// the step's real command run in the tree). The gate's
// environment drops a launcher's variables, so the controls are files
// (fail-after-<step> fails once <step>, stuck, has started;
// fail-after-finished-<step> once the runner has drained elastic <step>, which
// it judges before it handles any other step's exit). The
// fixture has its own HOME, so the runner's binary pins stay in it, and its
// own memory reading and ledger, so neither the host's memory nor the
// machine's queue decides a landing here. Oracle cases get a private cache.
import {type TestContext} from "node:test";
import {execFileSync} from "node:child_process";
import {chmodSync,mkdirSync,readFileSync,symlinkSync,writeFileSync} from "node:fs";
import {join,dirname} from "node:path";
import {fileURLToPath} from "node:url";
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import {oracleWorkspaceFixture} from "../differential/oracle-workspace-fixture.ts";
import type {fixtureDependencyCache} from "../inputs/dependency-inputs.ts";
import {copyModuleClosure} from "../gate/module-closure-fixture.ts";
import {PROFILE,removeRun,type RunOptions} from "./run.ts";
import {STEPS} from "../gate/step-table.mjs";
import {newTestScratch} from "../gate/test-scratch.ts";


// A control's wait for another step's event: a file appears in a directory, or
// holds a text, observed through the directory's change events, never a poll.
const WAIT_FOR = `import {existsSync,readFileSync,watch} from "node:fs";import {join} from "node:path";const [dir,name,text]=process.argv.slice(1),file=join(dir,name);const ready=()=>{try{return text?readFileSync(file,"utf8").includes(text):existsSync(file);}catch{return false;}};if(!ready())await new Promise(resolve=>{const watcher=watch(dir,()=>{if(ready()){watcher.close();resolve();}});if(ready()){watcher.close();resolve();}});`;

export const GATE = dirname(fileURLToPath(new URL("../gate/all.sh", import.meta.url)));

export function fixture(t: TestContext, {coldInstall = true}: {coldInstall?: boolean} = {}) {
  return runnerFixture(t, tree => oracleWorkspaceFixture(t, tree, {mode: "private", coldInstall}).cache);
}

/** The Clippy canary uses a checkout without an oracle dependency graph. */
export function runnerCanary(t: TestContext) {
  return runnerFixture(t, () => undefined);
}

function runnerFixture<Cache extends ReturnType<typeof fixtureDependencyCache> | undefined>(
  t: TestContext, prepare: (tree: string) => Cache,
) {
  // A red run keeps read-only captured inputs in its temporary directory: removeRun restores them first.
  const own = newTestScratch("landing-run"); t.after(() => removeRun(own));
  const tree = join(own, "tree"), gate = join(tree, "tooling/gate"), controls = join(own, "controls"), home = join(own, "home");
  const target = join(home, ".cache/target"), run = join(home, ".cache/runs/one");
  for (const dir of [gate, controls, target]) mkdirSync(dir, { recursive: true });
  copyModuleClosure(["tooling/gate/run.mjs"],tree);
  const cache = prepare(tree);
  writeFileSync(join(tree,".tool-versions"),`nodejs ${process.versions.node}\n`);
  symlinkSync(fileURLToPath(new URL("../gate/times.tsv", import.meta.url)), join(gate, "times.tsv"));
  const names = cache
    ? execFileSync("sh", [join(GATE, "all.sh"), "--list"], {env:fixtureEnvironment(t), encoding: "utf8" }).trim()
    : STEPS.map(row => row.name).join("\n");
  writeGateFixtureScript(join(gate, "all.sh"), `#!/bin/sh
controls=${JSON.stringify(controls)}
if [ "$1" = --list ]; then
cat <<'NAMES'
${names}
NAMES
exit 0
fi
if [ "$1" = --call ]; then
  step=$2
  control=$(cat "$controls/$step" 2>/dev/null || echo pass)
  waitfor() { node --input-type=module -e '${WAIT_FOR}' "$@"; }
  instrument() { printf '{"version":1,"verdict":"%s","kind":"%s","step":"%s","attempt":"%s","reason":"%s"}\\n' "$1" "$2" "$step" "$NTS_GATE_STEP_ATTEMPT" "$3" > "$NTS_GATE_STEP_RESULT"; exit 75; }
  if [ "$step" = program-oracles ]; then
    node --input-type=module -e 'import {createProgramOracleResults} from ${JSON.stringify(new URL("../differential/oracle-result-publisher.ts",import.meta.url).href)};import {programOracleDirectory} from ${JSON.stringify(new URL("../differential/oracle-result-scope.ts",import.meta.url).href)};import {oracleRecipeIdentity} from ${JSON.stringify(new URL("../differential/oracle-runtime.ts",import.meta.url).href)};import {join} from "node:path";createProgramOracleResults(join(programOracleDirectory(),"results"),oracleRecipeIdentity()).publish();' || exit $?
  fi
  echo "$step $NTS_TEST_PROFILE $NTS_BIN $CARGO_INCREMENTAL" >> "$controls/calls"
  [ "$step" = doctests ] && echo "$NTS_DOCTEST_CRATES" > "$controls/doctest-crates"
  case $control in
    pass) echo "  $step: every case as recorded"; exit 0 ;;
    target-dir) printf '%s' "$CARGO_TARGET_DIR" > "$controls/target-dir"; exit 0 ;;
    oracle-context) node --input-type=module -e 'import {readFileSync,writeFileSync} from "node:fs";import {createHash} from "node:crypto";const capture=JSON.parse(process.env.NTS_ORACLE_DEPENDENCIES),parent=readFileSync(${JSON.stringify(join(controls,"parent-record"))},"utf8");writeFileSync(${JSON.stringify(join(controls,"oracle-context.json"))},JSON.stringify({capture,imageSource:JSON.parse(readFileSync(capture.seal.record,"utf8")).source,parentSha256:createHash("sha256").update(readFileSync(parent)).digest("hex"),temporary:JSON.parse(process.env[${JSON.stringify(ENVIRONMENT_CONTEXT)}]).temporary}));'; exit $? ;;
    fail) echo "  $step: a recorded case went wrong"; exit 1 ;;
    "exec "*) eval "\${control#exec }"; exit $? ;;
    pending) echo "  pending: tests/x/a.ts is not recorded in results/x.tsv yet"; echo "  improved, record pending: tests/x/b.ts refused -> pass"; echo "  refresh requested: memory-census: x in results/memory-census/x.json"; exit 0 ;;
    pressure) [ -e "$controls/$step.pressured" ] && exit 0; : > "$controls/$step.pressured"; instrument INSTRUMENT memory-pressure "memory: 9.0 GB available" ;;
    always-pressure) instrument INSTRUMENT memory-pressure "memory: 9.0 GB available" ;;
    disk-full) [ -e "$controls/$step.full" ] && exit 0; : > "$controls/$step.full"; instrument INSTRUMENT disk-full "disk full (ENOSPC): write" ;;
    always-disk-full) instrument INSTRUMENT disk-full "disk full (ENOSPC): write" ;;
    prints-disk-full) echo "  $step: a recorded case prints: write: No space left on device"; echo "  $step: a recorded case went wrong"; exit 1 ;;
    output-disk-full) [ -e "$controls/$step.full" ] && exit 0; : > "$controls/$step.full"; echo "  $step: error: failed to write: No space left on device (os error 28)"; exit 1 ;;
    hung) instrument "NOT RUN" hung "no progress for 600 s" ;;
    stuck) echo "  $step: waits for ever"; : > "$controls/$step.started"; exec tail -f /dev/null ;;
    setup-instrument) instrument INSTRUMENT tooling-setup "fixture: the step's setup failed" ;;
    fail-after-finished-*) other=\${control#fail-after-finished-}; waitfor "$NTS_GATE_RUN_DIR" "$other.log" "step budget:" || exit $?; echo "  $step: a recorded case went wrong"; exit 1 ;;
    fail-after-*) other=\${control#fail-after-}; waitfor "$controls" "$other.started" || exit $?; echo "  $step: a recorded case went wrong"; exit 1 ;;
  esac
fi
exec node "$(dirname "$0")/run.mjs" "$@"
`);
  chmodSync(join(gate, "all.sh"), 0o755);
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: tree, encoding: "utf8", env: { ...fixtureEnvironment(t), GIT_CONFIG_GLOBAL: "/dev/null", GIT_AUTHOR_NAME: "a", GIT_AUTHOR_EMAIL: "a@a", GIT_COMMITTER_NAME: "a", GIT_COMMITTER_EMAIL: "a@a" } }).trim();
  if (!cache) { git("init", "-q", "-b", "main"); git("commit", "--allow-empty", "-qm", "owned runner"); }
  const commit = git("rev-parse", "HEAD");
  const memory = gateFixtureMemory(join(own, "memory"),tree);
  declareOwnMembers(memory,[process.pid]);
  const {slice}=fixtureToolingSlice(t);
  const build = join(own, "build.sh");
  writeFileSync(build, `#!/bin/sh\n[ "$(cat ${JSON.stringify(join(controls, "build"))} 2>/dev/null)" = fail ] && { echo "error[E0308]: mismatched types"; exit 101; }\nif [ "$1" != --no-compiler ]; then\nmkdir -p "$CARGO_TARGET_DIR/${PROFILE}" && echo "nts $CARGO_INCREMENTAL" > "$CARGO_TARGET_DIR/${PROFILE}/nts" && chmod +x "$CARGO_TARGET_DIR/${PROFILE}/nts"\nfi\necho "   Compiling nts-core"\n`);
  chmodSync(build, 0o755);
  writeFileSync(build,readFileSync(build,'utf8')+`
if [ "\${NTS_BUILD_DOCTESTS:-0}" = 1 ]; then
node --input-type=module - <<'JS'
import {realpathSync} from 'node:fs';
import {testInvocation} from './tooling/gate/test-profile.ts';
import {durableRecord} from './tooling/gate/durable-record.ts';
const invocation=testInvocation('doctests-build');
durableRecord(process.env.NTS_DOCTEST_PREPARATION,{version:2,status:0,buildFinished:true,artifacts:[{}],buildNamespace:realpathSync(invocation.targetDirectory),
invocation:{cwd:invocation.cwd,profileDirectory:invocation.profileDirectory,args:invocation.args}});
JS
fi
`);
  const control = (step: string, what: string) => writeFileSync(join(controls, step), what);
  const options = (steps: string[], extra: Partial<RunOptions> = {}): RunOptions => ({
    tree, target, run, commit, steps, build: [build,...(steps.includes('build')?[]:['--no-compiler'])], env: { ...fixtureEnvironment(t), HOME: home },
    ...extra, owned: { ...(extra.owned ?? { NTS_GATE_SLOTS: "4", ...memory, NTS_TOOLING_SLICE: slice }), ...cache?.owned },
  });
  return { own, tree, target, run, controls, control, options, memory, slice, cache, calls: () => { try { return readFileSync(join(controls, "calls"), "utf8").trim().split("\n"); } catch { return []; } } };
}

// A job that holds the ledger's room until a request waits behind it.
export const HOLDER = `import { mkdirSync, readdirSync, watch } from "node:fs";
const waiting = process.argv[1] + "/waiting";
mkdirSync(waiting, { recursive: true });
const asked = () => readdirSync(waiting).some(name => name.endsWith(".json"));
await new Promise(resolve => { const watcher = watch(waiting, () => { if (asked()) { watcher.close(); resolve(); } }); if (asked()) { watcher.close(); resolve(); } });`;
