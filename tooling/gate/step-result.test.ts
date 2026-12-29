import {assignTestValues, fixtureEnvironment} from "./test-environment.ts";
import {spawnTest} from "./test-wait.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, symlinkSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { delimiter, dirname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { CaseBudgetError, completedStep, DIAGNOSTIC_ONLY_PREFIX, firstLocatedDiagnostic, DISK_FULL_TAIL_LINES, DiskFullError, INSTRUMENT_DISPOSITIONS, diskFullFromOutput, PressureError, ToolingInstrumentError, instrumentPolicy, publishHung, publishRunaway, publishPressure, publishSelectorFailure, publishToolingFailure, readStepInstrument, stepVerdictText } from "./step-result.ts";
import { memoryDisposition, caseBudgetMessage } from "../census/worker-memory.ts";
import { testScratch } from "./test-scratch.ts";
import { UserBusUnreachableError } from "./user-manager.ts";
import { fixtureCargoEvidence } from "./cargo-artifact-fixture.ts";
import { gitArguments } from "./git-arguments/main.ts";
import { copyModuleClosure } from "./module-closure-fixture.ts";
import { ownMemory } from "./test-memory.ts";

test("the tests step logs bounded Cargo diagnostic blocks and keeps Cargo's verdict", t => {
  const root = testScratch(t, "cargo-link-diagnostic");
  const step = fileURLToPath(new URL("./tests.mjs", import.meta.url));
  const entry = relative(fileURLToPath(new URL("../../", import.meta.url)), step);
  copyModuleClosure([entry], root);
  mkdirSync(join(root, "node_modules"));
  symlinkSync(dirname(createRequire(import.meta.url).resolve("typescript/package.json")), join(root, "node_modules/typescript"));
  const target = join(root, "target");
  const binary = join(target, "nts-dev/deps/fixture");
  mkdirSync(dirname(binary), { recursive: true });
  mkdirSync(join(target, "nts-dev/.fingerprint"));
  writeFileSync(binary, "#!/bin/sh\nprintf 'test result: ok. 1 passed; 0 failed; 0 ignored\\n'\n", { mode: 0o755 });
  const bin = join(root, "bin");
  mkdirSync(bin);
  const input = join(root, "cargo-output.json");
  const receipt = join(root, "step.json");
  const env = fixtureEnvironment(t, {
    ...ownMemory(join(root, "owned")), CARGO_TARGET_DIR: target, NTS_BIN: join(root, "unused-nts"),
    NTS_GATE_STEP: "tests", NTS_GATE_STEP_ATTEMPT: "cargo-output", NTS_GATE_STEP_RESULT: receipt,
  });
  assignTestValues(env, { PATH: [bin, env.PATH].join(delimiter) });
  const options = { cwd: root, env, encoding: "utf8" as const };
  const initialized = spawnTest("git", gitArguments(["init", "--quiet"]), options);
  assert.equal(initialized.status, 0, initialized.stderr);
  writeFileSync(join(bin, "cargo"), `#!${process.execPath}
const {readFileSync}=require('node:fs'),{spawnSync}=require('node:child_process');
${fixtureCargoEvidence}
const target=fixtureTarget('fixture','bin');
if(process.argv[2]==='metadata'){
  if(process.argv.includes('--no-deps'))console.log(JSON.stringify({packages:[]}));
  else fixtureMetadata([target]);
}else{
  const messages=JSON.parse(readFileSync(${JSON.stringify(input)},'utf8'));
  if(messages){
    for(const message of messages){
      if(typeof message==='string')console.log(JSON.stringify({reason:'compiler-message',message:{rendered:message}}));
      else console.log(message.statusLine);
    }
    console.log(JSON.stringify({reason:'build-finished',success:false}));
    console.error('error: could not compile \x60nts-suite\x60 (bin "nts-suite" test) due to 1 previous error');
    process.exitCode=101;
  }else{
    const binary=${JSON.stringify(binary)};
    fixtureArtifact(target,binary,{executable:binary,test:true});
    console.log(JSON.stringify({reason:'build-finished',success:true}));
    const runner=Object.entries(process.env).find(([name])=>/^CARGO_TARGET_.*_RUNNER$/.test(name))[1];
    const recorded=spawnSync(runner,[binary],{stdio:'inherit'});
    if(recorded.status!==0)throw Error('fixture Cargo failed to record its test executable');
  }
}
`, { mode: 0o755 });

  const run = (messages: (string | { statusLine: string })[] | null) => {
    writeFileSync(input, JSON.stringify(messages));
    const ran = spawnTest(process.execPath, [join(root, entry)], options);
    const log = ran.stdout + ran.stderr;
    assert.equal(ran.status, messages ? 1 : 0, log);
    assert.equal(readStepInstrument(receipt, "tests", "cargo-output"), undefined, log);
    return { log, completion: JSON.stringify(completedStep(ran.status, ran.signal, log)) };
  };
  const linker = "  = note: rust-lld: error: undefined symbol: fixture_missing\n          >>> referenced by fixture.rs:1\n          rust-lld: error: No space left on device";
  const command = '  = note: "cc" '.concat("🦀".repeat(80_000));
  const messages = [
    `error: linking with \`cc\` failed: exit status: 1\n${command}\n${linker}\n\n`,
    "error: fixture second diagnostic\n  = help: second diagnostic detail\n",
    { statusLine: "test result: FAILED. 0 passed; 1 failed; 0 ignored" },
    "warning: unused variable\n  = note: hidden warning details\n",
    ["error[E0308]: mismatched types", "  --> src/fixture.rs:1:1",
      ...Array.from({ length: 70 }, (_, index) => `   | source detail ${index + 1}`), ""].join("\n"),
  ];
  const failure = run(messages);
  const display = failure.log.split("\n").map(line => line.startsWith(DIAGNOSTIC_ONLY_PREFIX)
    ? line.slice(DIAGNOSTIC_ONLY_PREFIX.length) : line).join("\n");
  assert.match(display, /note: "cc" .* \[line truncated\]\n  = note: rust-lld: error: undefined symbol: fixture_missing/);
  const commandLine = failure.log.split("\n").find(line => line.startsWith(DIAGNOSTIC_ONLY_PREFIX + '  = note: "cc" '))!;
  assert.ok(Buffer.byteLength(commandLine) <= 2048);
  assert.doesNotMatch(commandLine, /\uFFFD/);
  assert.ok(display.includes(`${linker}\nerror: fixture second diagnostic\n  = help: second diagnostic detail\n`), failure.log);
  assert.match(display, /test result: FAILED[^\n]*\nwarning: unused variable\nerror\[E0308\]: mismatched types\n  --> src\/fixture\.rs:1:1/);
  assert.doesNotMatch(failure.log, /hidden warning details|source detail 70/);
  assert.match(failure.log, /\[remaining rustc diagnostic lines omitted\]\nerror: could not compile[\s\S]*workspace \(building, doctests, recording\) exited 101/);
  assert.equal(completedStep(1, null, display).instrument?.kind, "disk-full", "without the marker, the linker note would cause a retry");

  const longDiagnostics = run([
    ...["first_symbol", "second_symbol"].map(symbol => `error: linking with \`cc\` failed: exit status: 1\n  = note: rust-lld: undefined symbol: ${symbol}\n${"          >>> referenced by fixture.rs:1\n".repeat(69)}\n`),
    { statusLine: "error: could not compile `first-target` due to 1 previous error" },
  ]);
  assert.match(longDiagnostics.log, /\[remaining Cargo diagnostic lines omitted\]\nerror: could not compile `first-target`[^\n]*\nerror: could not compile `nts-suite`/);
  assert.match(longDiagnostics.log, /note: rust-lld: undefined symbol: second_symbol/);
  assert.equal(longDiagnostics.log.split("\n").slice(1, -2).length, 60);
  const many = run(Array.from({ length: 70 }, (_, index) => `error: fixture error ${index + 1}\n`));
  assert.equal(many.log.split("\n").filter(line => line.startsWith("error: fixture error")).length, 60);
  const diskMessages = ["error: failed to write object file: No space left on device\n  = note: the output directory was full\n"];
  const disk = run(diskMessages);
  assert.equal(JSON.parse(disk.completion).instrument.kind, "disk-full");
  const collision = run([
    { statusLine: "unselected Cargo output" },
    { statusLine: DIAGNOSTIC_ONLY_PREFIX + "No space left on device" },
  ]);
  assert.match(collision.log, /Cargo failure output line 2 begins with reserved marker \[nts-diagnostic\]/);
  assert.equal(collision.completion, JSON.stringify({ verdict: "FAIL", reason: "exit 1" }));
  const success = run(null);
  assert.match(success.log, /1 test binaries, 0 doctest crate\(s\): 1 passed, 0 failed/);

  // Restore the old line filter in the private fixture and compare verdicts.
  const staged = join(root, entry);
  const source = readFileSync(staged, "utf8");
  const oldFilter = 'firstOut.split("\\n").filter(line => /^(error|NOT MEASURED|warning: unused|test .* FAILED|failures:|---- |test result:)/.test(line)).slice(0, 60).join("\\n")';
  assert.ok(source.includes("cargoFailureReport(firstOut, true)"));
  writeFileSync(staged, source.replace("cargoFailureReport(firstOut, true)", oldFilter));
  const control = run(messages);
  assert.doesNotMatch(control.log, /fixture_missing|No space left on device/);
  assert.ok(control.log.split("\n").every(line => !line.startsWith(DIAGNOSTIC_ONLY_PREFIX)));
  assert.equal(stepVerdictText(failure.log), control.log);
  assert.equal(failure.completion, JSON.stringify({ verdict: "FAIL", reason: "exit 1" }));
  assert.equal(success.completion, JSON.stringify({ verdict: "PASS", reason: "" }));
  assert.equal(control.completion, failure.completion);
  const diskControl = run(diskMessages);
  assert.equal(stepVerdictText(disk.log), diskControl.log);
  assert.equal(disk.completion, diskControl.completion);
  assert.equal(run(null).completion, success.completion);
});

// #1857 was refused with "this function has too many lines (102/100)" and no
// file: a failed step's reason names its first located diagnostic.
test("a failed step's reason names its first rustc or Clippy diagnostic with its place", () => {
  const clippy = [
    "    Checking nts-core v0.1.0 (/tree/compiler/core)",
    "error: could not find the configuration file, using defaults",
    "error: this function has too many lines (102/100)",
    "   --> compiler/core/src/lower/calls.rs:120:5",
    "    |",
    "120 | /     pub fn lower(&mut self) {",
    "    = help: for further information visit https://rust-lang.github.io/rust-clippy/master/index.html#too_many_lines",
    "",
    "error[E0308]: mismatched types",
    "  --> compiler/core/src/lib.rs:7:12",
    "error: could not compile `nts-core` (lib) due to 2 previous errors",
    "",
  ].join("\n");
  assert.equal(firstLocatedDiagnostic(clippy), "compiler/core/src/lower/calls.rs:120:5: error: this function has too many lines (102/100)");
  assert.equal(firstLocatedDiagnostic(clippy.split("\n").slice(8).join("\n")), "compiler/core/src/lib.rs:7:12: error: mismatched types");
  assert.equal(firstLocatedDiagnostic("error: could not compile `nts-core`\n  --> \n"), undefined, "a header with no place names none");
  assert.equal(firstLocatedDiagnostic("   --> compiler/core/src/lib.rs:7:12\n"), undefined, "a place with no header names none");
  assert.deepEqual(completedStep(1, null, clippy),
    { verdict: "FAIL", reason: "exit 1; first at compiler/core/src/lower/calls.rs:120:5: error: this function has too many lines (102/100)" });
  assert.deepEqual(completedStep(1, null, "FAILED: outcomes\n"), { verdict: "FAIL", reason: "exit 1" }, "a failure with no located diagnostic keeps its status alone");
});

test("an unmarked Node tooling failure keeps its prior completion", () => {
  const toolingLog = "checking tooling modules\nFATAL ERROR: Reached heap limit Allocation failed\n";
  assert.equal(stepVerdictText(toolingLog), toolingLog);
  assert.equal(JSON.stringify(completedStep(7, null, toolingLog)),
    JSON.stringify({ verdict: "FAIL", reason: "Node/V8 heap out of memory diagnostic; exit 7" }));
});

test("tooling transcript indentation preserves disk-full evidence", () => {
  const toolingLog = "  ✖ failing tests:\n  [diagnostic] No space left on device\n";
  assert.equal(stepVerdictText(toolingLog), toolingLog);
  const completion = completedStep(1, null, toolingLog);
  assert.equal(completion.verdict, "INSTRUMENT");
  assert.equal(completion.instrument?.kind, "disk-full");
});

test("one exhaustive disposition table validates every kind and decides operator holds",t=>{
  const dir=testScratch(t,"step-result-policies"),path=join(dir,"result.json");
  for(const [kind,policy] of Object.entries(INSTRUMENT_DISPOSITIONS)){
    const completedFailures=kind==="completed-regression"?1:undefined;
    const instrument={version:1,kind,verdict:policy.verdict,step:"control",attempt:"one",reason:"observed result",completedFailures};
    writeFileSync(path,JSON.stringify(instrument));assert.equal(readStepInstrument(path,"control","one")?.kind,kind);
    assert.deepEqual(instrumentPolicy(kind,completedFailures),policy);
    for(const verdict of ["PASS","FAIL","NOT RUN","INSTRUMENT"].filter(value=>value!==policy.verdict)){
      writeFileSync(path,JSON.stringify({...instrument,verdict}));assert.throws(()=>readStepInstrument(path,"control","one"),/invalid instrument/);
    }
  }
  assert.equal(instrumentPolicy("completed-regression"),undefined);
  assert.deepEqual(instrumentPolicy("tooling-setup",1),{verdict:"INSTRUMENT",disposition:"operator-hold"});
  writeFileSync(path,JSON.stringify({version:1,kind:"unclassified",step:"control",attempt:"one",reason:"unknown"}));
  assert.throws(()=>readStepInstrument(path,"control","one"),/invalid instrument/);
});
test("the native checker rejects adding an instrument kind without its disposition",t=>{
  const root=fileURLToPath(new URL("../../",import.meta.url)),binary=resolve(root,process.env.NTS_BIN??"target/release/nts");
  assert.ok(existsSync(binary),`compiler missing: ${binary}; set NTS_BIN`);
  const dir=testScratch(t, "step-result-typed");
  const source=readFileSync(new URL("./step-result.ts",import.meta.url),"utf8");
  const protocol=readFileSync(new URL('../differential/command-entry/instrument.ts',import.meta.url),'utf8');
  const result=protocol.slice(protocol.indexOf('export type InstrumentResult'),protocol.indexOf('export class ToolingInstrumentError'));
  const policy=result+source.slice(source.indexOf('type Disposition'),source.indexOf("export function instrumentPolicy"));
  writeFileSync(join(dir,"tsconfig.json"),JSON.stringify({compilerOptions:{strict:true,target:"ES2022",module:"ESNext",moduleResolution:"bundler",types:[]},files:["main.ts"]}));
  const check=text=>{writeFileSync(join(dir,"main.ts"),text);return spawnTest(binary,["frontend",dir,"--checkers","1","--no-acquire"],{cwd:root,encoding:"utf8",env:fixtureEnvironment(t)});};
  const good=check(policy);assert.equal(good.status,0,good.stdout+good.stderr);
  const changed=policy.replace("kind:'memory-pressure'|","kind:'unclassified-control'|'memory-pressure'|");assert.notEqual(changed,policy);
  const bad=check(changed);assert.equal(bad.status,2,bad.stdout+bad.stderr);assert.match(bad.stdout+bad.stderr,/unclassified-control/);
});

test('a disk-full failure publishes an instrument its owner retries, and a disk-capacity receipt is no instrument',t=>{
  const directory=testScratch(t,'disk-full-result'),path=join(directory,'result.json');
  const env={NTS_GATE_STEP_RESULT:path,NTS_GATE_STEP:'tests',NTS_GATE_STEP_ATTEMPT:'one'};
  const error=new DiskFullError(Object.assign(Error('ENOSPC: no space left on device, write'),{code:'ENOSPC'}));
  assert.equal(error.kind,'disk-full');assert.ok(error instanceof ToolingInstrumentError);
  publishToolingFailure(error,env);
  const row=readStepInstrument(path,'tests','one')!;
  assert.equal(row.kind,'disk-full');assert.match(row.reason,/ENOSPC/);
  assert.deepEqual(instrumentPolicy(row.kind),{verdict:'INSTRUMENT',disposition:'retry'});
  // A receipt from before statfs admission names a kind nothing reads now.
  writeFileSync(path,JSON.stringify({...row,kind:'disk-capacity'}));assert.throws(()=>readStepInstrument(path,'tests','one'),/invalid instrument/);
});
test("a failure is disk-full by its output only when the tail of its own output says ENOSPC, keeping the verdict it failed with",()=>{
  const failed={verdict:"FAIL" as const,reason:"exit 101"};
  for(const said of ["error: failed to write `target/x`: No space left on device (os error 28)","cp: error writing 'a': No space left on device","Error: (os error 28)"]){
    assert.deepEqual(diskFullFromOutput(`compiling\n${said}\nerror: could not compile`,failed),
      {kind:"disk-full",verdict:"INSTRUMENT",reason:"disk full (ENOSPC) by its own output; exit 101",evidence:"output",failed});
  }
  assert.equal(diskFullFromOutput("test result: FAILED. 1 passed; 1 failed",failed),null,"no strerror text: its own verdict");
  for(const quoted of ["✖ ENOSPC is classified by an error's structure or a process's own error output (0.4ms)","  AssertionError: expected 'disk full (ENOSPC) by its own output; exit 1'","write /x: ENOSPC"])
    assert.equal(diskFullFromOutput(quoted,failed),null,`the bare token is no evidence: ${quoted}`);
  assert.ok(diskFullFromOutput("Error: ENOSPC: no space left on device, write",failed),"libuv's lower-case strerror is");
  const early=["No space left on device",...Array.from({length:DISK_FULL_TAIL_LINES},(_,i)=>`line ${i}`)].join("\n");
  assert.equal(diskFullFromOutput(early,failed),null,"text above the tail, long before the failure, is not its evidence");
  assert.ok(diskFullFromOutput(early.split("\n").slice(1-DISK_FULL_TAIL_LINES).join("\n")+"\nNo space left on device",failed));
});
test("an aggregate kill is a budget verdict only when the case is exclusive", () => {
  assert.equal(memoryDisposition("aggregate-pressure", "exclusive"), "budget");
  assert.equal(memoryDisposition("aggregate-pressure", "parallel"), "pressure");
  for (const concurrency of ["exclusive", "parallel"] as const) {
    assert.equal(memoryDisposition("system-pressure", concurrency), "pressure");
    assert.equal(memoryDisposition("own-limit", concurrency), "budget");
    assert.equal(memoryDisposition(undefined, concurrency), undefined);
  }
  assert.equal(caseBudgetMessage("mandelbrot", 2 ** 30, "outcomes"), "mandelbrot exceeds the outcomes step's 1 GiB budget");
});
test("hung and broken tooling instruments cannot become ordinary assertion failures", t => {
  const directory = testScratch(t, "step-result-tooling");
  const path=join(directory,"result.json"),env={NTS_GATE_STEP_RESULT:path,NTS_GATE_STEP:"tooling",NTS_GATE_STEP_ATTEMPT:"one"};
  publishHung("silent test file; prior assertions retained",env);
  assert.equal(readStepInstrument(path,"tooling","one")?.verdict,"NOT RUN");
  publishRunaway("command used its CPU budget",env);
  assert.equal(readStepInstrument(path,"tooling","one")?.verdict,"NOT RUN");
  assert.equal(readStepInstrument(path,"tooling","one")?.kind,"runaway");
  for(const kind of ["tooling-setup","tooling-cleanup"] as const) {
    publishToolingFailure(new ToolingInstrumentError(kind,"no completed measurement"),env);
    const row=readStepInstrument(path,"tooling","one");assert.equal(row?.verdict,"INSTRUMENT");assert.equal(row?.kind,kind);
  }
  writeFileSync(path,JSON.stringify({version:1,verdict:"FAIL",kind:"hung",step:"tooling",attempt:"one",reason:"forged assertion verdict"}));
  assert.throws(()=>readStepInstrument(path,"tooling","one"),/invalid instrument/);
});
test("instrument records bind the step and attempt, and intermediate workers cannot publish", t => {
  const directory = testScratch(t, "step-result-run");
  const path = join(directory, "result.json"), env = { NTS_GATE_STEP_RESULT: path, NTS_GATE_STEP: "outcomes", NTS_GATE_STEP_ATTEMPT: "one" };
  publishPressure(new PressureError("aggregate pressure"), { ...env, NTS_CENSUS_POOL_WORKER: "1" });
  assert.equal(readStepInstrument(path, "outcomes", "one"), undefined);
  publishPressure(new Error("a real verdict"), env);
  assert.equal(readStepInstrument(path, "outcomes", "one"), undefined);
  publishPressure(new PressureError("system pressure"), env);
  assert.equal(readStepInstrument(path, "outcomes", "one")?.verdict, "INSTRUMENT");
  assert.throws(() => readStepInstrument(path, "outcomes", "two"), /invalid instrument/);
  assert.throws(() => readStepInstrument(path, "other", "one"), /invalid instrument/);
  publishPressure(new CaseBudgetError(caseBudgetMessage("mandelbrot", 2 ** 30, "outcomes")), env);
  assert.equal(readStepInstrument(path, "outcomes", "one")?.verdict, "FAIL");
  writeFileSync(path, "not json");
  assert.throws(() => readStepInstrument(path, "outcomes", "one"));
});

test("a selector infrastructure error is typed while a policy error stays an ordinary failure",t=>{
  const directory=testScratch(t,"step-result-selector");
  const path=join(directory,"result.json"),env={NTS_GATE_STEP_RESULT:path,NTS_GATE_STEP:"tooling",NTS_GATE_STEP_ATTEMPT:"one"};
  publishSelectorFailure(new Error("broken rule self-check"),env);assert.equal(readStepInstrument(path,"tooling","one"),undefined);
  const error=Object.assign(new Error("cargo metadata --no-deps --offline: missing toolchain"),{code:"NTS_SELECTION_INFRASTRUCTURE"});
  publishSelectorFailure(error,env);const result=readStepInstrument(path,"tooling","one")!;
  assert.equal(result.verdict,"INSTRUMENT");assert.equal(result.kind,"selector-setup");assert.match(result.reason,/cargo metadata/);
});


test("the real selector preload publishes its infrastructure error before the command exits",t=>{
  const directory=testScratch(t,"step-result-preload");
  const path=join(directory,"result.json");
  const result=spawnTest(process.execPath,["--import",new URL("./step-result.ts",import.meta.url).href,"--input-type=module","-e",`throw Object.assign(new Error('cargo metadata setup control'),{code:'NTS_SELECTION_INFRASTRUCTURE'});`],{encoding:"utf8",env:{...fixtureEnvironment(t),NTS_GATE_STEP_RESULT:path,NTS_GATE_STEP:"tooling",NTS_GATE_STEP_ATTEMPT:"preload"}});
  assert.notEqual(result.status,0);assert.match(result.stderr,/cargo metadata setup control/);
  assert.equal(readStepInstrument(path,"tooling","preload")?.kind,"selector-setup");
});


test("completed failures outrank liveness without converting missing measurements into failures",t=>{
  const directory=testScratch(t,"step-result-evidence");
  const path=join(directory,"result.json"),env={NTS_GATE_STEP_RESULT:path,NTS_GATE_STEP:"tooling",NTS_GATE_STEP_ATTEMPT:"one"};
  for(const publish of [publishHung,publishRunaway]){
    publish("unfinished control",env);
    let row=readStepInstrument(path,"tooling","one")!;
    assert.equal(row.verdict,"NOT RUN");assert.equal(instrumentPolicy(row.kind,row.completedFailures)?.disposition,"operator-hold");
    // A completed result can arrive while the aborted test stream drains.
    publish("unfinished control with a completed failure",env,1);
    row=readStepInstrument(path,"tooling","one")!;
    assert.equal(row.verdict,"FAIL");assert.equal(row.completedFailures,1);
    assert.deepEqual(instrumentPolicy(row.kind,row.completedFailures),{verdict:"FAIL",disposition:"verdict"});
    for(const count of [-1,0.5,"1",null]){
      const bad={...row,completedFailures:count};writeFileSync(path,JSON.stringify(bad));
      assert.throws(()=>readStepInstrument(path,"tooling","one"),/invalid instrument/);
      assert.equal(instrumentPolicy(bad.kind,bad.completedFailures),undefined);
    }
    for(const bad of [{...row,kind:"unknown"},{...row,completedFailures:0},{...row,verdict:"NOT RUN"}]){
      writeFileSync(path,JSON.stringify(bad));assert.throws(()=>readStepInstrument(path,"tooling","one"),/invalid instrument/);
      assert.notEqual(instrumentPolicy(bad.kind,bad.completedFailures)?.verdict,bad.verdict);
    }
  }
});

test('an unanswered user manager publishes a user-manager instrument its owner retries, and its step is INSTRUMENT, never FAIL',t=>{
  const directory=testScratch(t,'user-manager-result'),path=join(directory,'result.json');
  const env={NTS_GATE_STEP_RESULT:path,NTS_GATE_STEP:'tooling',NTS_GATE_STEP_ATTEMPT:'one'};
  const error=new UserBusUnreachableError('tooling-setup','systemd user bus unreachable: systemd-run --user --unit=a: Failed to start transient service unit: Connection timed out (its unit never started)');
  assert.equal(error.kind,'user-manager');assert.ok(error instanceof ToolingInstrumentError);
  publishToolingFailure(error,env);
  const row=readStepInstrument(path,'tooling','one')!;
  assert.equal(row.kind,'user-manager');assert.equal(row.verdict,'INSTRUMENT');
  assert.deepEqual(instrumentPolicy(row.kind),{verdict:'INSTRUMENT',disposition:'retry'});
  assert.deepEqual(completedStep(2,null,'',row),{verdict:'INSTRUMENT',reason:row.reason,instrument:row});
  // The same exit with no instrument of its own is the step's failure.
  assert.equal(completedStep(1,null,'Failed to start transient service unit: Connection timed out\n').verdict,'FAIL','text in a step\'s output is never the cause');
});
