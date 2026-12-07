import assert from "node:assert/strict";
import {createHash} from "node:crypto";
import {test} from "node:test";
import {join} from "node:path";
import {rejectLiveTestEffects} from "../gate/reject-live-test-effects.ts";
import {ToolingInstrumentError,publishToolingFailure} from "../differential/command-entry/instrument.ts";
import {OUTPUT_PREFIX_VERSION} from "../conformance/output-prefix.ts";
import {populationOf,harnessHashOf} from "./project.ts";
import {typescriptOracleIdentity} from "./suites/typescript.ts";
import {mergeTypeScriptRecord,parseObservation,parseTypeScriptRecord,serializeTypeScriptRecord,
  TYPESCRIPT_OBSERVATIONS_VERSION,TYPESCRIPT_RECORD_VERSION,type TypeScriptObservation} from "./typescript-record.ts";
import {comparisonLines,comparisonProblem,compareTypeScriptRun,fullTypeScriptRecord,observeTypeScriptCases,oracleCaseVerdict,
  pendingRecordedLine,pendingRecordWrite,pendingTypeScriptCases,preparedOracleIdentity,recordingCommit,recordWriterProblem,
  resumeCheckpoint,typeScriptReport,CENSUS_VERDICT_POLICY,type CheckpointHeader} from "./recorded-run.ts";

const pass: TypeScriptObservation = { kind: "pass" };
const wrong: TypeScriptObservation = { kind: "wrong", errorClass: "Test262Error",
  failure: { exit: 1, signal: null, output: "uncaught Test262Error: Expected 7, got 8" } };
const refused: TypeScriptObservation = { kind: "refused", diagnostics: [{ code: "NTS1001", where: "body" }] };
const invalid: TypeScriptObservation = { kind: "invalid-hir", validator: "CallArgumentType { expected: Float64, found: Erased }" };
const abort: TypeScriptObservation = { kind: "runtime-abort", failure: { exit: null, signal: "SIGABRT", output: "program aborted" } };
const host = (from: string, to: string, frame: number): TypeScriptObservation => ({ kind: "runtime-abort",
  failure: { exit: 1, signal: null, output: `Exception in thread "main" java.lang.ClassCastException: class nts.gen.${from} cannot be cast to class nts.gen.${to}\n\tat nts.gen.Program.method${frame}(Unknown Source)` } });
function row(observed: TypeScriptObservation): object {
  switch (observed.kind) {
    case "oracle-rejected": return {bucket:"oracle-rejected",why:observed.error,rejection:{exit:observed.exit,error:observed.error}};
    case "pass": return { bucket: "strict-pass" };
    case "wrong": return { bucket: "threw", thrown: observed.errorClass, runtimeFailure: observed.failure };
    case "wrong-output": return { bucket: "wrong-output", printed: observed.printed, nodeOutput: observed.nodeOutput, runtimeFailure: observed.failure };
    case "refused": return { bucket: "unsupported", why: "lowering", first: "test refusal", named: [],
      diagnostics: observed.diagnostics.map(d => ({ ...d, message: "test refusal", raw: "test refusal", named: [] })) };
    case "invalid-hir": return { bucket: "invalid-hir", validatorError: observed.validator };
    case "runtime-abort": return { bucket: "crash", runtimeFailure: observed.failure };
    case "build-failure": return observed.stage === "compiler-crash"
      ? { bucket: "crash", why: "emit", buildDiagnostic: observed.diagnostic }
      : { bucket: "unsupported", why: observed.stage, buildDiagnostic: observed.diagnostic };
  }
}

const digest = (text:string) => createHash("sha256").update(text).digest("hex");
const fixed=digest("oracle input");
const sdk={version:"fixture",rootPackageSha256:fixed,packageSha256:fixed,nativeSha256:fixed,nativePackageSha256:fixed};
type Oracle=ReturnType<typeof typescriptOracleIdentity>["oracle"];
function identity(sources:ReadonlyMap<string,string>=new Map()){
  const oracle:Oracle={version:1,typescript:sdk,options:"strict",toolchainCaptureSha256:fixed,publisherSha256:fixed,
    runtimeModulesSha256:fixed,childBootstrapSha256:fixed,executionSha256:fixed,assetsSha256:fixed,resolutionSha256:fixed,
    filesystemSha256:fixed,runtimeSha256:fixed,emitterSha256:fixed,loaderSha256:fixed,toolchainRecordSha256:fixed,
    dependencyRecipeSha256:digest(sources.get("oracle-dependencies.ts")??"recipe bytes")};
  return typescriptOracleIdentity({oracle:()=>oracle,hash:url=>digest(sources.get(url.pathname.split("/").at(-1)!)??url.pathname.split("/").at(-1)!)});
}

test("the CLI holds every recorded outcome and fails closed before recorded selection", async t => {
  const scratch="/typescript-record-fixture", familyPath="tests/typescript/record-protocol";
  const fixturePaths=["control","subject"].map(name=>`${familyPath}/${name}.ts`);
  const target=fixturePaths[0]!, fingerprint=digest("compiler").slice(0,16);
  const pin={sha:"a".repeat(40),clean:true,applied:null};
  const base={version:TYPESCRIPT_RECORD_VERSION,backend:"c" as const,commit:pin.sha,compiler:fingerprint,
    harness:harnessHashOf("ts"),under:"tests/typescript"};
  const recorded={metadata:base,cases:new Map(fixturePaths.map(path=>[path,pass]))};
  const sourceOracle=identity();
  const one=join(scratch,"one.tsv"),expected=join(scratch,"expected.tsv"),rows=join(scratch,"rows.jsonl");
  const json=join(scratch,"report.json"),instrumentFile=join(scratch,"instrument.json");
  const files = new Map<string,string>();
  rejectLiveTestEffects(t,{filesystem:{
    writeFileSync:(path:string,value:string)=>{
      assert.ok(path.startsWith(instrumentFile+"."));
      files.set(path,value);
    },
    renameSync:(from:string,to:string)=>{
      assert.equal(to,instrumentFile);
      assert.ok(files.has(from));
      files.set(to,files.get(from)!);
      files.delete(from);
    },
  }});
  const existsSync=(path:string)=>files.has(path);
  const writeFileSync=(path:string,text:string)=>{files.set(path,text);};
  const readFileSync=(path:string,_encoding:"utf8")=>{assert.ok(files.has(path),path);return files.get(path)!;};
  const oneRecord=serializeTypeScriptRecord({metadata:base,cases:new Map([[target,pass]])});
  const header=(under:string,oracleIdentity:unknown=sourceOracle,observations=TYPESCRIPT_OBSERVATIONS_VERSION):CheckpointHeader=>({
    fingerprint,under,harness:base.harness,output_prefix:OUTPUT_PREFIX_VERSION,verdict_policy:CENSUS_VERDICT_POLICY,observations,oracleIdentity,
  });
  function invoke(contents:string,observed:object,observations=TYPESCRIPT_OBSERVATIONS_VERSION,
    oracleIdentity:ReturnType<typeof identity>|null=sourceOracle,consumerOracle=sourceOracle) {
    writeFileSync(expected,contents);
    writeFileSync(rows,JSON.stringify(header(base.under,oracleIdentity??undefined,observations),(key,value)=>
      key==="oracleIdentity"&&oracleIdentity===null?undefined:value)+"\n"+JSON.stringify({path:target,...observed})+"\n");
    return consume({under:base.under,mode:"--check",file:expected,consumerOracle,named:{file:one,text:oneRecord},sample:1});
  }
  function consume({under,mode,file,consumerOracle=sourceOracle,named,sample=0,writerPin=pin}:{
    under:string;mode:"--record"|"--recorded"|"--record-pending"|"--check";file:string;
    consumerOracle?:ReturnType<typeof identity>;named?:{file:string;text:string};sample?:number;
    writerPin?:typeof pin|null;
  }){
    files.delete(json);
    files.delete(instrumentFile);
    const stdout:string[]=[];
    const result=(status:number,stderr="")=>({status,stdout:stdout.join("\n"),stderr});
    try{
      const writer=mode==="--record"||mode==="--record-pending";
      if(writer){
        const error=recordWriterProblem(mode,"/compiler/nts",writerPin);
        if(error)throw Error(error);
      }
      const contents=mode==="--record"?null:readFileSync(file,"utf8");
      const pending=contents===null?[]:pendingTypeScriptCases(contents,under,fixturePaths);
      const selected=populationOf(fixturePaths.map((path,index)=>({path,source_hash:String(index)})),{
        sample,backend:"c",named:named??(mode==="--recorded"?{file,text:contents!}:null),
      });
      if("refused" in selected)throw Error(selected.refused);
      const paths=selected.population.map((record:{path:string})=>record.path);
      const wantedPending=sample>0?pending.filter(path=>paths.includes(path)):pending;
      const skipped=new Set(writer?[]:wantedPending);
      const {rows:checkpoint}=resumeCheckpoint<{path:string;bucket:string;why?:string}>(rows,readFileSync(rows,"utf8"),header(under,consumerOracle),paths.filter((path:string)=>!skipped.has(path)));
      writeFileSync(rows,[JSON.stringify(header(under,consumerOracle)),...[...checkpoint.values()].map(row=>JSON.stringify(row))].join("\n")+"\n");
      const observations=observeTypeScriptCases(selected.population.map((record:{path:string})=>({record,gap:null})),checkpoint,skipped);
      if(mode==="--record"){
        const metadata={...base,under,commit:recordingCommit(writerPin)!};
        writeFileSync(file,fullTypeScriptRecord({metadata,cases:observations},fixturePaths));
      }
      const against=contents===null?null:compareTypeScriptRun(file,contents,observations,wantedPending);
      const problem=against&&comparisonProblem(against.comparison,["REGRESSED","CHANGED"]);
      const problems=problem?[problem]:[];
      if(against)stdout.push(...comparisonLines(file,against.comparison,new Set()));
      stdout.push(problem?`  NOT RECONCILED: ${problem}`:"  reconciled");
      if(mode==="--record-pending"&&against){
        const update=pendingRecordWrite(file,problems,false,against.recordUpdates.size);
        if("refusal" in update)stdout.push(update.refusal);
        else if(update.write){
          writeFileSync(file,mergeTypeScriptRecord(contents!,against.recordUpdates));
          stdout.push(pendingRecordedLine(file,against.recordUpdates.size));
        }
      }
      const outcomes=Object.fromEntries([...checkpoint].filter(([,row])=>row.bucket==="oracle-rejected")
        .map(([path,row])=>[path,oracleCaseVerdict(row.why)]));
      writeFileSync(json,JSON.stringify({...typeScriptReport(consumerOracle,observations),comparison:against?.comparison,outcomes}));
      return result(problems.length?1:0);
    }catch(error){
      if(error instanceof ToolingInstrumentError)publishToolingFailure(error,{
        NTS_GATE_STEP:"typescript-cases",NTS_GATE_STEP_ATTEMPT:"oracle-record-control",NTS_GATE_STEP_RESULT:instrumentFile,
      });
      stdout.push(`  INSTRUMENT FAILURE: ${error instanceof Error?error.message:String(error)}`);
      return result(2);
    }
  }

  for (const [before, after, word, status] of [
    [pass, wrong, "REGRESSED", 1], [refused, wrong, "REGRESSED", 1], [invalid, abort, "CHANGED", 1],
    [wrong, abort, "LOUD NOW", 0], [abort, wrong, "REGRESSED", 1],
    [wrong, { ...wrong, failure: { ...wrong.failure, output: wrong.failure.output + "9" } }, "CHANGED", 1],
    [wrong, refused, "REFUSES NOW", 0], [invalid, pass, "FIXED", 0], [refused, refused, "reproduces", 0],
    [host("Cell$29$", "Type27", 42), host("Cell$39$", "Type37", 52), "reproduces", 0],
    [host("Cell$29$", "Type27", 42), host("Tuple25", "Type37", 52), "CHANGED", 1],
  ] as const) {
    const cases = new Map(recorded.cases);
    cases.set(target, before);
    const result = invoke(serializeTypeScriptRecord({ metadata: recorded.metadata, cases }), row(after));
    assert.equal(result.status, status, result.stdout + result.stderr);
    assert.ok(existsSync(json),result.stdout+result.stderr);
    const report = JSON.parse(readFileSync(json, "utf8"));
    assert.equal(report.record_version, TYPESCRIPT_OBSERVATIONS_VERSION);
    assert.deepEqual(report.oracleIdentity, sourceOracle);
    assert.deepEqual(report.observations[target], parseObservation(after));
    assert.equal(report.comparison[word]?.length ?? 0, word === "reproduces" ? 0 : 1);
    if (word === "FIXED" || word === "REFUSES NOW" || word === "LOUD NOW") assert.ok(result.stdout.includes(`improved, record pending: ${target} `), result.stdout);
  }
  for (const stage of ["emit", "link", "compiler-crash"] as const) {
    const failure: TypeScriptObservation = { kind: "build-failure", stage, diagnostic: "error: invalid generated operand" };
    const cases = new Map(recorded.cases); cases.set(target, failure);
    const contents = serializeTypeScriptRecord({ metadata: recorded.metadata, cases });
    const reproduced = invoke(contents, row(failure));
    assert.equal(reproduced.status, 0, reproduced.stdout + reproduced.stderr);
    assert.deepEqual(JSON.parse(readFileSync(json, "utf8")).observations[target], failure);
    const fixed = invoke(contents, row(pass));
    assert.equal(fixed.status, 0, fixed.stdout + fixed.stderr);
    assert.equal(JSON.parse(readFileSync(json, "utf8")).comparison.FIXED.length, 1);
    const changed = invoke(contents, row({ ...failure, diagnostic: "error: different generated operand" }));
    assert.equal(changed.status, 1, changed.stdout + changed.stderr);
    assert.equal(JSON.parse(readFileSync(json, "utf8")).comparison.CHANGED.length, 1);
  }
  const withRefusal = new Map(recorded.cases);
  withRefusal.set(target, refused);
  const reworded = row(refused) as { diagnostics: { message: string; raw: string }[] };
  reworded.diagnostics[0].message = "reworded reason Queue<35>";
  reworded.diagnostics[0].raw = "reworded reason Queue<35>";
  const held = invoke(serializeTypeScriptRecord({ metadata: recorded.metadata, cases: withRefusal }), reworded);
  assert.equal(held.status, 0, held.stdout + held.stderr);
  assert.deepEqual(JSON.parse(readFileSync(json, "utf8")).observations[target], refused);
  const checkerRefusal: TypeScriptObservation = { kind: "refused", diagnostics: [{ code: "TS2322", where: "body" }] };
  const changedCode = invoke(serializeTypeScriptRecord({ metadata: recorded.metadata, cases: withRefusal }), row(checkerRefusal));
  assert.equal(changedCode.status, 0, changedCode.stdout + changedCode.stderr);
  assert.equal(JSON.parse(readFileSync(json, "utf8")).comparison["REFUSES DIFFERENTLY"].length, 1, "a refusal for other reasons is accepted");
  assert.ok(changedCode.stdout.includes(`refuses differently, record pending: ${target} `), changedCode.stdout);
  const withValidator = new Map(recorded.cases);
  withValidator.set(target, { kind: "invalid-hir", validator: "Queue<35>#push TypeId(42) type 43 at: 7" });
  const shifted = invoke(serializeTypeScriptRecord({ metadata: recorded.metadata, cases: withValidator }),
    { bucket: "invalid-hir", validatorError: "Queue<45>#push TypeId(52) type 53 at: 7" });
  assert.equal(shifted.status, 0, shifted.stdout + shifted.stderr);
  assert.equal(JSON.parse(readFileSync(json, "utf8")).observations[target].validator, "Queue<N>#push TypeId(N) type N at: 7");
  const contents = serializeTypeScriptRecord(recorded);
  // Preparation publishes the source recipe before the checkpoint identity is observed.
  let prepared=false;
  const resumedIdentity=await preparedOracleIdentity(async()=>{prepared=true;},()=>{
    assert.equal(prepared,true);
    return identity();
  });
  const resumed=invoke(contents,row(pass),TYPESCRIPT_OBSERVATIONS_VERSION,sourceOracle,resumedIdentity);
  assert.equal(resumed.status,0,resumed.stdout+resumed.stderr);
  assert.deepEqual(JSON.parse(readFileSync(json,"utf8")).observations[target],pass);
  assert.deepEqual(JSON.parse(readFileSync(json,"utf8")).oracleIdentity,sourceOracle);

  // A case the record has no row for is pending: listed, and not a failure.
  const pending = invoke(contents.split("\n").filter(line => !line.startsWith(target + "\t")).join("\n"), row(pass));
  assert.equal(pending.status, 0, pending.stdout + pending.stderr);
  assert.ok(pending.stdout.includes(`pending: ${target} is not recorded in ${expected} yet`), pending.stdout);
  assert.equal(JSON.parse(readFileSync(json, "utf8")).comparison.pending.length, 1);
  // The compiler is unchanged in every arm. Old rows must not bypass a new
  // source oracle or a changed single-case materialization contract.
  const changedOracleIdentity = structuredClone(sourceOracle);
  changedOracleIdentity.oracle.emitterSha256 = "0".repeat(64);
  const changedRoots = structuredClone(sourceOracle);
  changedRoots.materializer.roots = ["src/main.ts"];
  for (const identity of [null, changedOracleIdentity, changedRoots]) {
    const result = invoke(contents, row(pass), TYPESCRIPT_OBSERVATIONS_VERSION, identity);
    assert.equal(result.status, 2, result.stdout + result.stderr);
    assert.match(result.stdout + result.stderr, /missing or different TypeScript oracle identity/);
    assert.equal(existsSync(json), false, "changed-oracle rows cannot publish a run artifact");
    assert.equal(readFileSync(rows, "utf8").trim().split("\n").length, 2, "rejected resume leaves its checkpoint intact");
  }
  const unchangedAdapter=invoke(contents,row(pass),TYPESCRIPT_OBSERVATIONS_VERSION,sourceOracle,identity());
  assert.equal(unchangedAdapter.status,0,unchangedAdapter.stdout+unchangedAdapter.stderr);
  assert.deepEqual(JSON.parse(readFileSync(json,"utf8")).oracleIdentity,sourceOracle);
  for(const path of ["oracle-dependencies.ts","typescript-oracle-results.ts"]){
    const changed=invoke(contents,row(pass),TYPESCRIPT_OBSERVATIONS_VERSION,sourceOracle,identity(new Map([[path,"changed bytes"]])));
    assert.equal(changed.status,2,changed.stdout+changed.stderr);
    assert.match(changed.stdout+changed.stderr,/missing or different TypeScript oracle identity/);
    assert.equal(existsSync(json),false,`${path} changed and cannot publish a run artifact`);
    assert.equal(readFileSync(rows,"utf8").trim().split("\n").length,2,`${path} changed and leaves the checkpoint intact`);
  }
  for (const [mutated, message] of [
    [contents + "tests/typescript/missing-source.ts\t{\"kind\":\"pass\"}\n", "recorded case gone missing"],
    [contents + contents.split("\n")[1] + "\n", "duplicate recorded case"],
    [contents.replace(/"version":[234]/, '"version":99'), "unsupported TypeScript record version"],
  ]) {
    const result = invoke(mutated, row(pass));
    assert.equal(result.status, 2, result.stdout + result.stderr);
    assert.ok((result.stdout + result.stderr).includes(message), result.stdout + result.stderr);
    assert.equal(existsSync(json), false, "an unmeasured run must not publish a report");
  }
  const unmeasured = invoke(contents, { bucket: "timeout" });
  assert.equal(unmeasured.status, 2, unmeasured.stdout + unmeasured.stderr);
  assert.equal(existsSync(json), false, "a timeout cannot become an expected result");
  for (const observed of [{ bucket: "memory-cap", why: "emit resident scope" },
    { bucket: "infrastructure-error", why: "the toolchain did not survive the link" }]) {
    await t.test(`failed instrument ${observed.bucket}`, () => {
      const stopped = invoke(contents, observed);
      assert.equal(stopped.status, 2, stopped.stdout + stopped.stderr);
      assert.equal(existsSync(json), false, "a failed instrument cannot publish a measured report");
    });
  }
  const oldRows = invoke(contents, row(pass), TYPESCRIPT_OBSERVATIONS_VERSION - 1);
  assert.equal(oldRows.status, 2, oldRows.stdout + oldRows.stderr);
  assert.match(oldRows.stdout + oldRows.stderr, /versioned raw observations/);
  assert.equal(existsSync(json), false, "old diagnostic locations cannot become a current record");

  const rejected:TypeScriptObservation={kind:'oracle-rejected',exit:1,error:'Test262Error: sameValue'};
  const beforeCases=new Map(recorded.cases);beforeCases.set(target,wrong);
  const changedOracle=invoke(serializeTypeScriptRecord({metadata:recorded.metadata,cases:beforeCases}),row(rejected));
  assert.equal(changedOracle.status,1,changedOracle.stdout+changedOracle.stderr);
  assert.equal(JSON.parse(readFileSync(json,'utf8')).comparison.CHANGED.length,1);
  const rejectedCases=new Map(recorded.cases);rejectedCases.set(target,rejected);
  const rejectedContents=serializeTypeScriptRecord({metadata:{...recorded.metadata,version:4},cases:rejectedCases});
  const oracleReproduction=invoke(rejectedContents,row(rejected));
  assert.equal(oracleReproduction.status,0,oracleReproduction.stdout+oracleReproduction.stderr);
  const reproducedReport=JSON.parse(readFileSync(json,'utf8'));
  assert.deepEqual(reproducedReport.observations[target],rejected);
  assert.equal(reproducedReport.outcomes[target]?.outcome,'no-verdict');
  await t.test('a stopped oracle keeps the typed CLI instrument contract', () => {
    const instrument=invoke(rejectedContents,{bucket:'oracle',why:'loader failed'});
    assert.match(instrument.stdout+instrument.stderr,/ToolingInstrumentError|oracle not measured/);
    assert.equal(existsSync(json),false,'a loader failure cannot satisfy an expected rejection');
    const heldInstrument=JSON.parse(readFileSync(instrumentFile,'utf8'));
    assert.equal(heldInstrument.kind,'tooling-setup');assert.equal(heldInstrument.verdict,'INSTRUMENT');
    t.diagnostic('oracle-stop-proof '+JSON.stringify({status:instrument.status,kind:heldInstrument.kind,verdict:heldInstrument.verdict,reportExists:existsSync(json)}));
    assert.equal(instrument.status,2,instrument.stdout+instrument.stderr);
  });

  // Write a complete real family through --record, then consume that exact
  // file through --recorded, the mode each typescript-<backend> step uses. Saved raw
  // observations isolate the record protocol from the compiler defect itself.
  const under = target.slice(0, target.lastIndexOf("/"));
  const family = [...recorded.cases].filter(([path]) => path.startsWith(under + "/"));
  const output = join(scratch, "written.tsv");
  const failure: TypeScriptObservation = { kind: "build-failure", stage: "link", diagnostic: "error: invalid generated operand" };
  const observed = new Map(family); observed.set(target, failure);
  function run(mode:"--record"|"--recorded"|"--record-pending",file:string,saved:ReadonlyMap<string,TypeScriptObservation>){
    writeFileSync(rows,JSON.stringify(header(under))+"\n"+[...saved].map(([path,value])=>JSON.stringify({path,...row(value)})).join("\n")+"\n");
    return consume({under,mode,file});
  }
  const written = run("--record", output, observed);
  assert.equal(written.status, 0, written.stdout + written.stderr);
  assert.deepEqual(parseTypeScriptRecord(readFileSync(output, "utf8")).cases.get(target), failure);
  const reproduced = run("--recorded", output, observed);
  assert.equal(reproduced.status, 0, reproduced.stdout + reproduced.stderr);
  assert.match(reproduced.stdout, /reconciled/);

  // The gate's mode, with a case the record has no row for yet: pending, listed and not run.
  const other = family.map(([path]) => path).find(path => path !== target)!;
  const partial = join(scratch, "partial.tsv");
  writeFileSync(partial, readFileSync(output, "utf8").split("\n").filter(line => !line.startsWith(other + "\t")).join("\n"));
  const gate = run("--recorded", partial, observed);
  assert.equal(gate.status, 0, gate.stdout + gate.stderr);
  assert.ok(gate.stdout.includes(`pending: ${other} is not recorded in ${partial} yet`), gate.stdout);
  assert.deepEqual(Object.keys(JSON.parse(readFileSync(json, "utf8")).observations), [target], "a pending case is not measured at landing");
  // The full check's writer: the pending row and the improved one, every other line byte for byte.
  const recordHeader = readFileSync(partial, "utf8").split("\n")[0];
  const better = new Map(observed); better.set(target, pass);
  const recordedPending = run("--record-pending", partial, better);
  assert.equal(recordedPending.status, 0, recordedPending.stdout + recordedPending.stderr);
  assert.match(recordedPending.stdout, /recorded 2 pending or improved row\(s\)/);
  const after = readFileSync(partial, "utf8");
  assert.equal(after.split("\n")[0], recordHeader, "the header is kept");
  assert.deepEqual(parseTypeScriptRecord(after).cases, new Map([[target, pass], [other, observed.get(other)!]]));
  assert.equal(run("--record-pending", partial, better).status, 0);
  assert.equal(readFileSync(partial, "utf8"), after, "nothing pending or improved changes nothing");
  const worse = new Map(better); worse.set(target, wrong);
  const blocked = run("--record-pending", partial, worse);
  assert.equal(blocked.status, 1, blocked.stdout + blocked.stderr);
  assert.match(blocked.stdout, /REGRESSED[\s\S]*not recorded/, "a regression still fails, and blocks the write");
  assert.equal(readFileSync(partial, "utf8"), after);

  for (const [mode,file] of [["--record",join(scratch,"must-not-publish.tsv")],["--record-pending",partial]] as const) {
    const unpinned=consume({under,mode,file,writerPin:null});
    assert.equal(unpinned.status, 2, unpinned.stdout + unpinned.stderr);
    assert.match(unpinned.stdout, /not a pin/);
  }
  assert.equal(existsSync(join(scratch, "must-not-publish.tsv")), false);
  assert.equal(readFileSync(partial, "utf8"), after);
});
