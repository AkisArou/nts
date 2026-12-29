import {cargoSync} from './cargo.ts';
import {gitArguments} from "./git-arguments/main.ts";
import {copyModuleClosure} from "./module-closure-fixture.ts";
import {testEnvironment} from "./test-environment.ts";
import assert from "node:assert/strict";
import {readRustTestObservations} from "./rust-test-measurement.ts";
import {completedStep,readStepInstrument} from "./step-result.ts";
import {fixtureInput} from "./reader-inputs/main.ts";
import {waitFor} from "./test-wait.ts";
import { spawn, spawnSync, type SpawnSyncReturns } from "node:child_process";
import {liveProcessStat,readProcessStat,unreadableIsAbsent} from "../differential/process-stat/main.ts";
import { appendFileSync, existsSync, linkSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { createRequire } from 'node:module';
import { dirname, join } from "node:path";
import { test } from "node:test";
import { pruneTestArtifacts } from "./test-artifacts.ts";

const testsStep=fixtureInput(new URL("./tests.mjs",import.meta.url),{dataNamespaces:{}});

function assertFixtureToolchain(root:string):void {
  const channel=/^channel\s*=\s*"([^"]+)"/m.exec(readFileSync(new URL('../../rust-toolchain.toml',import.meta.url),'utf8'))![1]!;
  const info=JSON.parse(readFileSync(join(root,'target/.rustc_info.json'),'utf8')) as {outputs:Record<string,{success?:boolean;stdout?:string}>};
  const versions=Object.values(info.outputs).filter(row=>row.success&&row.stdout?.startsWith('rustc ')).map(row=>/^rustc (\d+\.\d+\.\d+)\b/.exec(row.stdout!)?.[1]);
  assert.equal(versions.length,1,'the fixture build recorded its compiler version');
  const version=versions[0];assert.ok(version);
  assert.equal(version.split('.').slice(0,channel.split('.').length).join('.'),channel,'the fixture build ran the pinned compiler');
  process.stdout.write('fixture build rustc: '+version+'\n');
}

/** Stage the parsed module graph, then give the tree its own Git inventory. */
function testsFixture(root: string): void {
  copyModuleClosure([testsStep], root);
  // Package acquisition is separate from executable-module staging.
  mkdirSync(join(root,'node_modules'));
  symlinkSync(dirname(createRequire(import.meta.url).resolve('typescript/package.json')),join(root,'node_modules/typescript'));
  const initialized = spawnSync("git", gitArguments(["init", "--quiet"]), {cwd: root, encoding: "utf8",
    env: {...testEnvironment(), GIT_DIR: join(root,".git"), GIT_WORK_TREE: root,
      GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1"}});
  assert.equal(initialized.status, 0, initialized.stderr);
}

function testsHelper(root: string, owned: NodeJS.ProcessEnv, nativeTail = false): {args:string[];env:NodeJS.ProcessEnv} {
  return {args:[join(root, "tooling/gate/tests.mjs"),...(nativeTail?["--native-tail"]:[])],env:testEnvironment({
    // This workspace exercises Cargo replay and never invokes the compiler.
    NTS_BIN: join(root, "unused-nts"),
    CARGO_TARGET_DIR: join(root, "target"), CARGO_BUILD_JOBS: "1",
    CARGO_INCREMENTAL: undefined, NTS_TEST_PROFILE: undefined, NTS_TESTS_JOBS: "1",
    NTS_GATE_COSTS_DIR: join(root, "costs"), ...owned,
  })};
}
function runTestsHelper(root: string, owned: NodeJS.ProcessEnv = {}, nativeTail=false): SpawnSyncReturns<string> {
  const {args,env}=testsHelper(root,owned,nativeTail);
  return spawnSync(process.execPath, args, {cwd: root, encoding: "utf8", env});
}

function assertHelperOutcome(result: SpawnSyncReturns<string>, arm: string, status: number | "nonzero", outcome: RegExp): string {
  const spawnError = result.error as NodeJS.ErrnoException | undefined;
  const diagnostic = [
    `tests.mjs (${arm}) exited with status ${result.status ?? "<none>"}`,
    `signal ${result.signal ?? "<none>"}`,
    `spawn error ${spawnError ?? "<none>"}${spawnError?.code === "ENOBUFS" ? " (output truncated by spawn buffer limit)" : ""}`,
    "-- stdout --", result.stdout ?? "",
    "-- stderr --", result.stderr ?? "",
  ].join("\n");
  assert.ok(!result.error && result.signal === null && result.status !== null, diagnostic);
  if (status === "nonzero") assert.notEqual(result.status, 0, diagnostic);
  else assert.equal(result.status, status, diagnostic);
  assert.match(result.stdout, outcome, diagnostic);
  return diagnostic;
}

function assertFailedReplay(result: SpawnSyncReturns<string>): string {
  return assertHelperOutcome(result, "failed product replay", "nonzero", /2 passed, 1 failed/);
}

test("the gate tests helper names a spawn failure before checking its outcome", () => {
  const root = mkdtempSync(join(tmpdir(), "nts-test-helper-launch-"));
  try {
    const result = spawnSync(process.execPath, ["--version"], {
      cwd: join(root, "missing"),
      encoding: "utf8",
    });
    assert.throws(() => assertFailedReplay(result), (error: unknown) => {
      assert.ok(error instanceof assert.AssertionError);
      assert.match(error.message, /exited with status <none>/);
      assert.match(error.message, /spawn error .*ENOENT/);
      return true;
    });
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("the gate tests helper replays Cargo's environment from incremental nts-dev artifacts", async () => {
  const root = mkdtempSync(join(tmpdir(), "nts-test-build-env-"));
  try {
    testsFixture(root);
    mkdirSync(join(root, "src"));
    const profile=readFileSync(new URL("../../Cargo.toml",import.meta.url),"utf8").split(/(?=^\[)/m).find(part=>part.startsWith("[profile.nts-dev]"))!;
    writeFileSync(join(root, "Cargo.toml"), '[package]\nname="gate-build-env"\nversion="0.0.0"\nedition="2024"\n'+profile);
    writeFileSync(join(root, "build.rs"), 'fn main() { println!("cargo:rustc-env=ACTUAL_OPT_LEVEL={}", std::env::var("OPT_LEVEL").unwrap()); }\n');
    const lib=join(root,"src/lib.rs"),clean=`/// \`\`\`
/// assert_eq!(gate_build_env::documented(), 7);
/// \`\`\`
pub fn documented() -> u8 { 7 }
#[test] fn optimized_build() {
      assert_eq!(env!("ACTUAL_OPT_LEVEL"), "3");
      assert_eq!(std::env::var("CARGO_INCREMENTAL").unwrap(), "1");
      assert_eq!(std::env::var("NTS_CHECKERS").unwrap(), "1");
      assert!(cfg!(debug_assertions));
}
#[test] fn runs_in_its_package() { assert!(std::path::Path::new("src/lib.rs").exists()); }
`;
    writeFileSync(lib,clean);
    assertHelperOutcome(runTestsHelper(root), "successful replay", 0, /1 test binaries, 1 doctest crate\(s\): 2 passed, 0 failed/);
    assertFixtureToolchain(root);
    assert.ok(existsSync(join(root,"target/nts-dev/incremental")));
    assert.equal(existsSync(join(root,"target/debug")),false);

    // An instrument abort makes its case unmeasured. Its diagnostics and
    // libtest status cannot create a replay failure or erase a real one.
    const receipt=join(root,"step-result.json");
    const step={NTS_GATE_STEP:"tests",NTS_GATE_STEP_ATTEMPT:"control",NTS_GATE_STEP_RESULT:receipt};
    const instrument=()=>readStepInstrument(receipt,step.NTS_GATE_STEP,step.NTS_GATE_STEP_ATTEMPT);
    appendFileSync(lib,`
#[test] fn stalled_guard() {
    let reports = std::path::PathBuf::from(std::env::var_os("NTS_RUST_TEST_INSTRUMENTS").unwrap());
    std::fs::write(reports.join("stalled_guard"), "guard stalled").unwrap();
    panic!("NOT MEASURED: guard stalled\\nNo space left on device in guard output");
}
`);
    assertHelperOutcome(runTestsHelper(root,step),"instrument-only guard",2,/2 passed, 0 failed, 0 ignored, 1 not measured/);
    assert.equal(instrument()?.verdict,"INSTRUMENT");
    assert.match(instrument()?.reason??"",/stalled_guard: guard stalled/);
    rmSync(receipt);
    const failing='\n#[test] fn real_failure() { panic!("product-control"); }\n';
    appendFileSync(lib,failing);
    const mixed=runTestsHelper(root,step);
    assertHelperOutcome(mixed,"guard and completed assertion",1,/2 passed, 1 failed, 0 ignored, 1 not measured/);
    assert.match(mixed.stdout,/product-control/);
    assert.equal(instrument(),undefined);
    assert.equal(completedStep(mixed.status,mixed.signal,mixed.stdout+mixed.stderr).verdict,"FAIL");

    // A scheduling record that cannot be written never changes a completed verdict.
    writeFileSync(lib,clean+failing);
    const writer=join(root,"tooling/gate/durable-record.ts"),source=readFileSync(writer,"utf8");
    const writeSite="writeFileSync(record.file!,bytes);publish(record);";
    assert.equal(source.split(writeSite).length,2,"intercept the durable write once");
    writeFileSync(writer,"let observationWrites=0;\n"+source.replace(writeSite,`
      if(path.endsWith("/rust-test-units.json")&&++observationWrites===Number(process.env.TEST_OBSERVATION_WRITE_FAULT)){
        throw Object.assign(new Error("No space left on device writing rust-test-units.json"),{code:"ENOSPC"});
      }
      ${writeSite}
    `));
    const measurement=join(root,"tooling/gate/rust-test-measurement.ts"),measurementSource=readFileSync(measurement,"utf8");
    const placement="const step=enabled?toolingSlice():undefined;";
    assert.equal(measurementSource.split(placement).length,2,"replace the fixture's measurement slice placement once");
    writeFileSync(measurement,measurementSource.replace(placement,"const step=undefined;"));
    for(const failedWrite of [1,2]){
      const observationRun=join(root,`observation-write-${failedWrite}-fault`);
      const observations=runTestsHelper(root,{...step,NTS_GATE_RUN_DIR:observationRun,TEST_OBSERVATION_WRITE_FAULT:String(failedWrite)},true);
      const diagnostic=assertHelperOutcome(observations,`failed timing observation write ${failedWrite}`,1,/2 passed, 1 failed/);
      assert.equal(instrument(),undefined);
      const verdict=completedStep(observations.status,observations.signal,observations.stdout+observations.stderr);
      assert.equal(verdict.verdict,"FAIL",`${verdict.instrument?.kind??verdict.reason}\n${diagnostic}`);
      assert.equal(observations.stderr.match(/^\[nts-diagnostic\] Rust test scheduling history unwritten: .*No space left on device/gm)?.length,1);
      const retained=readRustTestObservations(observationRun);
      assert.ok(retained,"the other scheduling observation was published");
      assert.deepEqual(retained.width,failedWrite===1?{planned:1,achieved:1}:undefined);
    }
    writeFileSync(measurement,measurementSource);writeFileSync(writer,source);

    // A doctest runs in Cargo's own pass, and one that fails fails the step.
    writeFileSync(lib,clean+'/// ```\n/// panic!("doctest-product-control");\n/// ```\npub fn failing_doc() {}\n');
    const doctest=runTestsHelper(root,step);
    const diagnostic=assertHelperOutcome(doctest,"failed doctest",1,/test result: FAILED\. 1 passed; 1 failed/);
    assert.match(doctest.stdout,/test-profile workspace .* exited 101/,diagnostic);
    assert.equal(instrument(),undefined);

    // A signal reaches the running producer, and the step ends only once it has.
    const live=join(root,"live"),release=join(root,"release");
    const wait='std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/live"), std::process::id().to_string()).unwrap();\n    while !std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/release")).exists() { std::thread::yield_now(); }\n';
    for(const [producer,body] of [
      ["replay",'#[test] fn live_replay() {\n    '+wait+'}\n'],
      ["doctest",'/// ```\n/// gate_build_env::live();\n/// ```\npub fn live() {\n    '+wait+'}\n'],
    ] as const){
      rmSync(live,{force:true});rmSync(release,{force:true});writeFileSync(lib,clean+body);
      const {args,env}=testsHelper(root,{}),child=spawn(process.execPath,args,{cwd:root,env,stdio:["ignore","pipe","pipe"]});
      let output="";child.stdout.on("data",chunk=>{output+=chunk;});child.stderr.on("data",chunk=>{output+=chunk;});
      const exited=()=>child.exitCode!==null||child.signalCode!==null;
      const closed=new Promise(resolve=>child.once("close",resolve));
      try{
        await waitFor(`the live ${producer}`,()=>existsSync(live)&&readFileSync(live,"utf8")!=="",{timeoutMs:300_000,stopped:()=>exited()?output:undefined});
        const pid=Number(readFileSync(live,"utf8"));
        child.kill("SIGTERM");
        await waitFor(`the step ending after its SIGTERM (${producer})`,exited,{timeoutMs:180_000});
        assert.equal(child.exitCode,143,output);
        assert.notEqual(readProcessStat(pid,liveProcessStat,unreadableIsAbsent)?.live,true,`the step ended before its ${producer}\n${output}`);
        assert.doesNotMatch(output,/not closed/,output);
      }finally{writeFileSync(release,"");await closed;}
    }
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("Cargo rebuilds pruned feature/incremental variants while build-script output stays valid", () => {
  const root = mkdtempSync(join(tmpdir(), "nts-test-cache-"));
  try {
    mkdirSync(join(root, "src"));
    writeFileSync(join(root, "Cargo.toml"), '[package]\nname="cache-control"\nversion="0.0.0"\nedition="2024"\n[features]\nother=[]\n');
    writeFileSync(join(root, "build.rs"), 'fn main() { std::fs::write(std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("private.rs"), "pub const VALUE: u8 = 7;").unwrap(); }\n');
    writeFileSync(join(root, "src/lib.rs"), 'include!(concat!(env!("OUT_DIR"), "/private.rs"));\n#[test] fn generated_value() { assert_eq!(VALUE, 7); assert!(format!("{}", std::backtrace::Backtrace::force_capture()).contains("src/lib.rs:")); }\n');
    const cargo = (args: string[], env: Record<string, string> = {}) => {
      const result = cargoSync(args, {
        cwd: root, encoding: "utf8",
        env: { ...testEnvironment(), CARGO_TARGET_DIR: join(root, "target"), CARGO_BUILD_JOBS: "1", CARGO_INCREMENTAL: "0", CARGO_PROFILE_DEV_DEBUG: "line-tables-only", CARGO_PROFILE_DEV_OPT_LEVEL: "1", CARGO_TERM_COLOR: "never", ...env },
      });
      assert.equal(result.status, 0, `${result.stdout}\n${result.stderr}`);
      return result;
    };
    const build = (features: string[] = [], env: Record<string, string> = {}) => {
      const result = cargo(["test", "--offline", "--no-run", "--message-format=json", ...features], env);
      return result.stdout.split("\n").filter(Boolean).map((line) => JSON.parse(line))
        .filter((event) => event.reason === "compiler-artifact" && event.profile.test && event.executable)
        .map((event) => event.executable);
    };
    const old = build([], { CARGO_INCREMENTAL: "1" });
    assertFixtureToolchain(root);
    const oldIncremental = build(["--features", "other"], { CARGO_INCREMENTAL: "1" });
    const current = build(["--features", "other"]);
    assert.equal(old.length, 1);
    assert.equal(current.length, 1);
    assert.notEqual(old[0], current[0]);
    assert.notEqual(oldIncremental[0], current[0]);
    const profile = dirname(dirname(current[0]));
    const outputs = readdirSync(join(profile, "build"))
      .map((dir) => join(profile, "build", dir, "out/private.rs")).filter(existsSync);
    assert.ok(outputs.length > 0, "a real build script produced private.rs");
    const before = outputs.map((path) => readFileSync(path, "utf8"));
    const outsideLink = join(root, "linked-test");
    linkSync(old[0], outsideLink);
    assert.equal(pruneTestArtifacts(current).binaries, 1, "prune the old incremental variant, keep hardlinked executables");
    assert.equal(existsSync(oldIncremental[0]), false);
    rmSync(outsideLink);
    const sidecar = old[0] + ".d";
    assert.ok(existsSync(sidecar));
    assert.equal(pruneTestArtifacts(current).binaries, 1);
    assert.equal(existsSync(old[0]), false);
    assert.equal(existsSync(sidecar), false);
    assert.ok(existsSync(current[0]));
    assert.deepEqual(outputs.map((path) => readFileSync(path, "utf8")), before);
    const warm = cargo(["test", "--offline", "--features", "other"]);
    assert.doesNotMatch(warm.stderr, /Compiling cache-control/, "the current variant stays incremental");
    assert.match(warm.stdout, /1 passed; 0 failed/);
    cargo(["test", "--offline"], { CARGO_INCREMENTAL: "1" }); // Missing old executable must rebuild.
    assert.ok(existsSync(old[0]));
    rmSync(old[0]);
    symlinkSync(current[0], old[0]);
    assert.equal(pruneTestArtifacts(current).binaries, 0, "keep symlinks");

  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
