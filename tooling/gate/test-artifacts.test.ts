import {cargoSync} from './cargo.ts';
import {gitArguments} from "./git-arguments/main.ts";
import {copyModuleClosure} from "./module-closure-fixture.ts";
import {testEnvironment} from "./test-environment.ts";
import assert from "node:assert/strict";
import {readDoctestCalls,readInputTraceIndex,type InputIndexObservation,type InputSubject} from "./rust-test-inputs.ts";
import {authenticateRustInputTrace} from './rust-input-authentication.ts';
import {readFileObservation,retainedFileObserverReceipt,type InputAttempt,type ObservationEnd,type ObservationRow} from './file-input-observer.ts';
import {readStepInstrument} from "./step-result.ts";
import { spawnSync, type SpawnSyncReturns } from "node:child_process";
import { appendFileSync, copyFileSync, existsSync, linkSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir, userInfo } from "node:os";
import { createRequire } from 'node:module';
import { dirname, join } from "node:path";
import { test } from "node:test";
import { gzipSync } from "node:zlib";
import { pruneTestArtifacts } from "./test-artifacts.ts";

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
  copyModuleClosure(["tooling/gate/tests.mjs"], root);
  // The traced observer's image reader uses the installed TypeScript parser.
  // Package acquisition is separate from executable-module staging.
  mkdirSync(join(root,'node_modules'));
  symlinkSync(dirname(createRequire(import.meta.url).resolve('typescript/package.json')),join(root,'node_modules/typescript'));
  const initialized = spawnSync("git", gitArguments(["init", "--quiet"]), {cwd: root, encoding: "utf8",
    env: {...testEnvironment(), GIT_DIR: join(root,".git"), GIT_WORK_TREE: root,
      GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1"}});
  assert.equal(initialized.status, 0, initialized.stderr);
}

function runTestsHelper(root: string, trace: string, owned: NodeJS.ProcessEnv = {}): SpawnSyncReturns<string> {
  return spawnSync(process.execPath, [join(root, "tooling/gate/tests.mjs")], {
    cwd: root,
    encoding: "utf8",
    env: testEnvironment({
      // This workspace exercises Cargo replay and never invokes the compiler.
      NTS_BIN: join(root, "unused-nts"),
      CARGO_TARGET_DIR: join(root, "target"), CARGO_BUILD_JOBS: "1",
      CARGO_INCREMENTAL: undefined, NTS_TEST_PROFILE: undefined, NTS_TESTS_JOBS: "1",
      NTS_GATE_COSTS_DIR: join(root, "costs"), NTS_RUST_INPUT_TRACE: trace, ...owned,
    }),
  });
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

test("the file input observer distinguishes an incomplete drain from unreadable attempt facts", async () => {
  const root=mkdtempSync(join(tmpdir(),'nts-test-fact-verdict-'));
  try {
    const empty={hex:'',error:0,truncated:false,null:false};
    const attempt:InputAttempt={kind:'attempt',id:'1',tid:1,tgid:1,ppid:0,birth:'1',parentBirth:'0',
      syscall:'openat',operation:'open',outcome:'unknown',canceled:true,factsComplete:false,args:['0','0','0','0','0','0'],
      cwd:{...empty,error:2},image:empty,argvRead:false,argv:empty,paths:[],dirfds:[]};
    const rows:ObservationRow[]=[{kind:'start',version:2,mechanism:'seccomp-user-notification',noNewPrivileges:true},
      {kind:'root-start',root:1},attempt,{kind:'root-exit',root:1,exit:0,signal:0}];
    const end:ObservationEnd={kind:'complete',complete:false,root:1,entered:true,execErrno:0,exit:0,signal:0,
      attempts:1,errors:1,drainComplete:true,observerSignal:0};
    for(const [drainComplete,message] of [
      [true,'file input observer: unreadable or truncated attempt facts'],
      [false,'file input observer: incomplete census (attempts 1/1, errors 1)'],
    ] as const){
      const file=join(root,`drain-${drainComplete}.gz`);
      writeFileSync(file,gzipSync([...rows,{...end,drainComplete}].map(row=>JSON.stringify(row)+'\n').join('')));
      const visited:ObservationRow['kind'][]=[];
      await assert.rejects(readFileObservation(file,row=>{visited.push(row.kind);}),{message});
      assert.deepEqual(visited,['start','root-start']);
    }
  } finally { rmSync(root,{recursive:true,force:true}); }
});

function retainRawCaptures(root:string,scratch:string):string|undefined {
  const captures=readdirSync(root,{withFileTypes:true}).filter(entry=>entry.isDirectory()).flatMap(entry=>
    readdirSync(join(root,entry.name),{withFileTypes:true})
      .filter(file=>file.isFile()&&/\.raw\.gz(?:\.pending\.[1-9]\d*)?$/.test(file.name))
      .map(file=>({directory:entry.name,name:file.name})));
  if(!captures.length)return;
  mkdirSync(scratch,{recursive:true});
  const kept=mkdtempSync(join(scratch,'failed-rust-input-'));
  for(const {directory,name} of captures)copyFileSync(join(root,directory,name),join(kept,directory+'-'+name));
  return kept;
}

test('raw capture retention preserves unpublished Cargo and replay artifacts',()=>{
  const root=mkdtempSync(join(tmpdir(),'nts-retain-raw-trace-'));
  try{
    const traces=join(root,'traces'),cargo=join(traces,'cargo'),replay=join(traces,'replay'),scratch=join(root,'scratch');
    mkdirSync(cargo,{recursive:true});mkdirSync(replay);
    assert.equal(retainRawCaptures(traces,scratch),undefined);
    writeFileSync(join(cargo,'cargo.raw.gz.pending.41'),'unpublished Cargo bytes');
    writeFileSync(join(replay,'binary-0.raw.gz.pending.42'),'unpublished replay bytes');
    writeFileSync(join(replay,'binary-1.raw.gz'),'published replay bytes');
    writeFileSync(join(replay,'binary-0.index.jsonl.gz'),'index bytes');
    const kept=retainRawCaptures(traces,scratch);
    assert.ok(kept);
    assert.deepEqual(readdirSync(kept).sort(),[
      'cargo-cargo.raw.gz.pending.41','replay-binary-0.raw.gz.pending.42','replay-binary-1.raw.gz',
    ]);
    assert.equal(readFileSync(join(kept,'cargo-cargo.raw.gz.pending.41'),'utf8'),'unpublished Cargo bytes');
    assert.equal(readFileSync(join(kept,'replay-binary-0.raw.gz.pending.42'),'utf8'),'unpublished replay bytes');
  }finally{rmSync(root,{recursive:true,force:true});}
});

test("the gate tests helper replays Cargo's environment from incremental nts-dev artifacts", async t => {
  const root = mkdtempSync(join(tmpdir(), "nts-test-build-env-"));
  try {
    testsFixture(root);
    mkdirSync(join(root, "src"));
    const profile=readFileSync(new URL("../../Cargo.toml",import.meta.url),"utf8").split(/(?=^\[)/m).find(part=>part.startsWith("[profile.nts-dev]"))!;
    writeFileSync(join(root, "Cargo.toml"), '[package]\nname="gate-build-env"\nversion="0.0.0"\nedition="2024"\n'+profile);
    writeFileSync(join(root, "build.rs"), 'fn main() { println!("cargo:rustc-env=ACTUAL_OPT_LEVEL={}", std::env::var("OPT_LEVEL").unwrap()); }\n');
    writeFileSync(join(root, "src/lib.rs"), `#[test] fn optimized_build() {
      assert_eq!(env!("ACTUAL_OPT_LEVEL"), "3");
      assert_eq!(std::env::var("CARGO_INCREMENTAL").unwrap(), "1");
      assert_eq!(std::env::var("NTS_CHECKERS").unwrap(), "1");
      assert!(cfg!(debug_assertions));
    }\n`);
    mkdirSync(join(root,'runtime-data'));writeFileSync(join(root,'runtime-data/value'),'runtime');
    appendFileSync(join(root,'src/lib.rs'),'\n/// ```\n/// std::env::set_current_dir("runtime-data").unwrap();\n/// assert_eq!(std::fs::read_to_string("value").unwrap(), "runtime");\n/// ```\npub fn doc_input() {}\n#[test] fn runtime_input() {\nassert_eq!(std::fs::read_to_string("runtime-data/value").unwrap(), "runtime");\nassert!(std::fs::read_to_string("runtime-data/missing").is_err());\nassert_eq!(std::fs::read_dir("runtime-data").unwrap().count(), 1);\n}\n');
    const trace=join(root,'input-trace');
    const result = runTestsHelper(root, trace);
    assertHelperOutcome(result, "successful replay", 0, /1 test binaries, 1 doctest crate\(s\): 2 passed, 0 failed/);
    assertFixtureToolchain(root);
    const cargo:{observations:InputIndexObservation[]}={observations:[]},binary:{observations:InputIndexObservation[]}={observations:[]};
    await readInputTraceIndex(join(trace,'cargo.index.jsonl.gz'),row=>{if(row.kind==='observation')cargo.observations.push(row);});
    const index=await readInputTraceIndex(join(trace,'binary-0.index.jsonl.gz'),row=>{if(row.kind==='observation')binary.observations.push(row);});
    assert.equal(index.header.target?.source,'src/lib.rs');
    const retainedCalls=readDoctestCalls(join(trace,'doctest-calls'));
    assert.equal(retainedCalls.length,1,'the actual executable doctest call survives command scratch cleanup');
    const observerReceipt=retainedFileObserverReceipt(JSON.parse(readFileSync(join(trace,'observer-receipt.json'),'utf8')));
    const independentlyDerived=await authenticateRustInputTrace({root,cwd:root,raw:join(trace,'cargo.raw.gz'),index:join(trace,'cargo.index.jsonl.gz'),
      observer:observerReceipt,doctestCalls:retainedCalls});
    assert.equal(independentlyDerived.complete.terminal.complete,true);
    const named=(subject:InputSubject)=>subject.kind==='descriptor'?subject.target:subject.anchor.kind==='absolute'?subject.name:subject.anchor.path+'/'+subject.name;
    assert.ok(cargo.observations.some(row=>row.phase==='doctest-runtime'&&row.source==='src/lib.rs'&&row.cwd===join(root,'runtime-data')&&row.subjects.some(subject=>subject.kind==='path'&&subject.name==='value'&&named(subject)===join(root,'runtime-data/value'))));
    assert.ok(cargo.observations.some((row:{phase:string})=>row.phase==='rustdoc-setup'));
    assert.ok(binary.observations.some(row=>row.subjects.some(subject=>named(subject)===join(root,'runtime-data/missing'))&&row.outcome==='unknown'));
    assert.ok(binary.observations.some(row=>row.subjects.some(subject=>named(subject)===join(root,'runtime-data'))&&row.operation==='directory'));
    assert.ok(existsSync(join(root,"target/nts-dev/incremental")));
    assert.equal(existsSync(join(root,"target/debug")),false);
    // Mutate only the private staged observer: successful product tests with
    // incomplete observations must keep their named instrument diagnostic.
    const observer=join(root,'tooling/gate/file-input-observer.c'),before=readFileSync(observer,'utf8');
    const completion='bool complete = drained && !errors && !output_failed;';
    const broken=before.replace(completion,'if (strstr(argv[command_index], "/deps/")) drained = false;\n  '+completion);
    assert.notEqual(broken,before);writeFileSync(observer,broken);
    const stepResult=join(root,'step-result.json');
    const step = {NTS_GATE_STEP:'tests',NTS_GATE_STEP_ATTEMPT:'trace-control',NTS_GATE_STEP_RESULT:stepResult};
    const unmeasured = runTestsHelper(root, join(root, "broken-trace"), step);
    assertHelperOutcome(unmeasured, "incomplete replay census", 2, /NOT MEASURED: Rust test inputs: Error: file input observer: incomplete census/);
    const instrument=readStepInstrument(stepResult,'tests','trace-control');
    assert.ok(instrument);assert.equal(instrument.verdict,'INSTRUMENT');assert.equal(instrument.kind,'tooling-setup');
    assert.match(instrument.reason,/file input observer: incomplete census/);
    // A completed product failure remains a failure even with the same broken census.
    rmSync(stepResult);appendFileSync(join(root,'src/lib.rs'),'\n#[test] fn real_failure() { panic!("product-control"); }\n');
    const product = runTestsHelper(root, join(root, "failed-product-trace"), step);
    const productDiagnostic=assertFailedReplay(product);
    assert.match(product.stdout,/NOT MEASURED: Rust test inputs: Error: file input observer: incomplete census/,productDiagnostic);
    assert.equal(existsSync(stepResult),false);
    // Break the first pass census before replay. The child explains its early end on stderr.
    const incompleteDrain=before.replace(completion,'drained = false;\n  '+completion);
    writeFileSync(observer,incompleteDrain);
    const early = runTestsHelper(root, join(root, "incomplete-cargo-trace"));
    assert.throws(() => assertFailedReplay(early), (error: unknown) => {
      assert.ok(error instanceof assert.AssertionError);
      assert.match(error.message, /exited with status 2/);
      assert.match(error.message, /-- stdout --\n  Rust integration layout: 0 checked harnesses\n\n-- stderr --/);
      assert.match(error.message, /-- stderr --\nNOT MEASURED: Rust test inputs: Error: file input observer: incomplete census/);
      return true;
    });
    // Force incomplete facts on the first attempt as well as an incomplete
    // drain. The combined faults must preserve the Cargo owner's failed status.
    const attemptRow='  fprintf(output,\n          "{\\"kind\\":\\"attempt\\",';
    const incompleteFacts=incompleteDrain.replace(attemptRow,'  if (attempts == 0) complete = false;\n'+attemptRow);
    assert.notEqual(incompleteFacts,incompleteDrain);
    writeFileSync(observer,incompleteFacts);
    appendFileSync(join(root,'src/lib.rs'),'\n/// ```\n/// panic!("doctest-product-control");\n/// ```\npub fn failing_doc_input() {}\n');
    const doctest = runTestsHelper(root, join(root, "failed-doctest-trace"), step);
    const diagnostic = assertHelperOutcome(doctest, "failed doctest", 1, /test result: FAILED\. 1 passed; 1 failed/);
    assert.match(doctest.stdout,/test-profile workspace .* exited 101/, diagnostic);
    assert.match(doctest.stderr,/NOT MEASURED: Rust test inputs: Error: file input observer: incomplete census/, diagnostic);
    assert.equal(existsSync(stepResult),false);
  } catch (error) {
    const issue=process.env.NTS_RUST_INPUT_FAILURE_ISSUE;
    if(issue&&/^[1-9]\d*$/.test(issue)){
      const kept=retainRawCaptures(root,join(userInfo().homedir,'.cache','nts-scratch',issue));
      if(kept)t.diagnostic('Retained unexpected Rust input captures in '+kept);
    }
    throw error;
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
