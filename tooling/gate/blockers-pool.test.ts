import {copyModuleClosure} from './module-closure-fixture.ts';
import {fixtureEnvironment} from "./test-environment.ts";
import { waitFor } from "./test-wait.ts";
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { createServer } from "node:net";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { fixturePool, fixtureWorker } from "../conformance/blockers-pool.ts";
import { createTokenPool } from "./token-pool.ts";

const HERE = dirname(fileURLToPath(import.meta.url));
const blockerEntry=relative(fileURLToPath(new URL('../..',import.meta.url)),fileURLToPath(new URL('../conformance/blockers-check.mjs',import.meta.url)));
const names = ["a-slow", "b-fast", "c-middle"];
function harness(t: { after: (fn: () => void) => void }, fixtureNames = names) {
  const root = mkdtempSync(join(tmpdir(), "nts-blockers-pool-"));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  for (const path of ["tooling/conformance", "tooling/gate", "tooling/jvm", "runtime/jvm", "napi", "tmp"]) mkdirSync(join(root, path), {recursive:true});
  copyFileSync(join(HERE, "../../runtime/jvm/test-vm-flags.txt"), join(root, "runtime/jvm/test-vm-flags.txt"));
  writeFileSync(join(root, "napi/node_api.h"), "");
  const trace = join(root, "trace.jsonl");
  writeFileSync(trace, "");
  for (const name of fixtureNames) {
    const dir = join(root, "tests/refusals", name);
    mkdirSync(join(dir, "src"), {recursive:true});
    writeFileSync(join(dir, "tsconfig.json"), `{"extends":"../tsconfig.base.json"}`);
    writeFileSync(join(dir, "src/main.ts"), "// expect: nothing refused\nexport function value() { return 1; }\n");
  }
  writeFileSync(join(root, "tests/refusals/tsconfig.base.json"), "{}");
  copyModuleClosure([blockerEntry,...["conformance/blockers-child.mjs", "conformance/blockers-pool.ts", "conformance/node-deps.mjs", "conformance/addon-manifest.ts", "gate/tokens.mjs", "jvm/vm-flags.ts"].map(path=>"tooling/"+path)],root,
    {dataNamespaces:{'tests/refusals':'blocker pool private cases'}});
  assert.deepEqual(readdirSync(join(root,'tests/refusals')).sort(),[...fixtureNames,'tsconfig.base.json'].sort(),'the pool control runs only its private cases');
  const compiler = join(root, "compiler");
  writeFileSync(compiler, `#!${process.execPath}
const fs = require('node:fs'), path = require('node:path');
async function main() {
const {waitFor}=await import(${JSON.stringify(new URL("./test-wait.ts",import.meta.url).href)});
const name = path.basename(path.dirname(process.argv.at(-1)));
const event = stage => fs.appendFileSync(process.env.TRACE, JSON.stringify({name,stage})+'\\n');
event('start');
if(process.env.LINK==='1'){
 // What a build of a platform program writes beside its project (nts_surfaces::link).
 const project=path.dirname(process.argv.at(-1));
 fs.appendFileSync(process.env.TRACE+'.projects',JSON.stringify({project,base:fs.realpathSync(path.join(project,'../tsconfig.base.json'))})+'\\n');
 fs.mkdirSync(path.join(project,'node_modules/@nts'),{recursive:true});
 fs.writeFileSync(path.join(project,'node_modules/@nts/.nts-publication-lock'),'');
}
if(name==='a-slow' && process.env.ORDER_BARRIER==='1') {
 await waitFor('the other admitted fixture to finish',()=>fs.existsSync(process.env.TRACE+'.fast-finished'));
}
if(process.env.FAIL_FIXTURE===name){
 for(const other of (process.env.FAILURE_WAITS_FOR??'').split(',').filter(Boolean)) {
  await waitFor('the preceding fixture '+other,()=>fs.existsSync(process.env.TRACE+'.'+other+'.finished'));
 }
 console.error('original compiler failure');process.exit(7);
}
console.log(process.env.BAD_FIXTURE === name ? 'NTS1001 test refusal' : 'nothing refused');
event('end');
fs.writeFileSync(process.env.TRACE+'.'+name+'.finished','');
if(name==='b-fast') fs.writeFileSync(process.env.TRACE+'.fast-finished','');
}
main().catch(error=>{console.error(error);process.exitCode=1;});
`, {mode:0o755});
  const run = (jobs: number, extra = {}) => new Promise<{status:number|null;stdout:string;stderr:string}>((resolve, reject) => {
    const child = spawn(process.execPath, [join(root, blockerEntry)], {
      cwd:root, env:{...fixtureEnvironment(t), NTS_COMPILER:compiler, NTS_GATE_JOBS:String(jobs), TMPDIR:join(root,"tmp"),
        NTS_NAPI_INCLUDE:join(root,"napi"), TRACE:trace, NTS_GATE_TOKENS:"", NTS_GATE_TOKEN_HELD:"", ...extra},
    });
    let stdout="",stderr="";
    child.stdout.setEncoding("utf8").on("data", s => { stdout+=s; });
    child.stderr.setEncoding("utf8").on("data", s => { stderr+=s; });
    child.on("error",reject);
    child.on("close",status => resolve({status,stdout,stderr}));
  });
  return {root,trace,run};
}

test("real fixture workers hold one token each, obey admission, and report in fixture order", async t => {
  const h=harness(t);
  let open=false;
  const observations: any[]=[];
  const pool=createTokenPool({width:2,free:()=>open ? 2-pool.total : 0,claim:()=>1,observe:(e: any)=>observations.push(e)});
  await pool.start();
  t.after(async()=>{pool.close();await pool.closed;});
  const ran=h.run(3,{ORDER_BARRIER:"1",NTS_GATE_TOKENS:pool.addr,NTS_GATE_STEP:"blockers",NTS_GATE_CASE_COSTS_DIR:join(h.root,"costs")});
  let ended: Awaited<typeof ran> | undefined;
  void ran.then(result=>{ended=result;});
  await waitFor("all three blocked fixture requests",()=>pool.waiting.length===3,{
    stopped:()=>ended ? `fixture workers exited ${ended.status}: ${ended.stderr}` : undefined,
  });
  assert.equal(readFileSync(h.trace,"utf8"),"", "no compiler before token admission");
  open=true; pool.grant();
  const result=await ran;
  assert.equal(result.status,0,result.stdout+result.stderr);
  assert.equal(result.stderr,"");
  assert.equal(result.stdout,names.map(n=>`  guard ok    ${n}\n`).join("")+"\n  3 fixture(s), 3 as expected, 0 needing a person\n");
  const trace=readFileSync(h.trace,"utf8").trim().split("\n").map(s=>JSON.parse(s));
  assert.notEqual(trace.find(e=>e.stage==="end").name,"a-slow");
  const grants=observations.filter(e=>e.event==="token.grant");
  assert.equal(grants.length,3);
  assert.equal(pool.peak.get("blockers"),2);
  assert.deepEqual(grants.map(e=>JSON.parse(Buffer.from(e.context.slice(7),"base64url").toString()).project).sort(),
    names.map(n=>`tests/refusals/${n}/tsconfig.json`));
});

test("each fixture compiles from its copy in a mirror of the tree, so what a build writes beside it stays out of the tree", async t => {
  const h=harness(t);
  const listing=(dir: string): string[]=>readdirSync(dir,{withFileTypes:true}).flatMap(e=>[relative(h.root,join(dir,e.name)),...(e.isDirectory()?listing(join(dir,e.name)):[])]).sort();
  const before=listing(join(h.root,"tests"));
  const result=await h.run(2,{LINK:"1"});
  assert.equal(result.status,0,result.stdout+result.stderr);
  assert.match(result.stdout,/3 fixture\(s\), 3 as expected, 0 needing a person/);
  assert.deepEqual(listing(join(h.root,"tests")),before,"the tree's fixtures gained nothing");
  const projects=readFileSync(h.trace+".projects","utf8").trim().split("\n").map(s=>JSON.parse(s));
  assert.deepEqual(projects.map(p=>p.project.split("/").at(-1)).sort(),names);
  for(const {project,base} of projects){
    assert.ok(!project.startsWith(join(h.root,"tests")+"/"),`${project} is not the tree's own fixture`);
    assert.equal(base,join(h.root,"tests/refusals/tsconfig.base.json"),"a fixture's relative extends still reaches the tree's file");
  }
});

test("a missing worker import exits before token admission and never starts a compiler", async t => {
  const h=harness(t);
  rmSync(join(h.root,"tooling/conformance/node-deps.mjs"));
  const pool=createTokenPool({width:2,free:()=>0,claim:()=>1});
  await pool.start();t.after(async()=>{pool.close();await pool.closed;});
  const result=await h.run(3,{NTS_GATE_TOKENS:pool.addr,NTS_GATE_STEP:"blockers"});
  assert.notEqual(result.status,0);
  assert.match(result.stderr,/ERR_MODULE_NOT_FOUND/);
  assert.match(result.stderr,/node-deps\.mjs/);
  assert.equal(pool.waiting.length,0);
  assert.equal(readFileSync(h.trace,"utf8"),"");
});

test("a changed expectation keeps the serial fixture messages, counts, and nonfatal verdict", async t => {
  const h=harness(t);
  const serial=await h.run(1,{BAD_FIXTURE:"b-fast"});
  const concurrent=await h.run(3,{BAD_FIXTURE:"b-fast"});
  assert.equal(serial.status,0,serial.stderr);
  assert.equal(concurrent.status,serial.status);
  // The old interpreter retains its random scratch root when a fixture changes.
  const stable=(s: string)=>s.replace(/^  kept .*\n/gm,"");
  assert.equal(stable(concurrent.stdout),stable(serial.stdout));
  assert.equal(concurrent.stderr,serial.stderr);
  assert.match(concurrent.stdout,/REGRESSED   b-fast/);
  assert.match(concurrent.stdout,/3 fixture\(s\), 2 as expected, 1 needing a person/);
  assert.equal(concurrent.stdout.match(/^  kept /gm)?.length,1);
});

test("a failed fixture stops feeding, drains admitted work, and cannot become a green result", async () => {
  const started: string[]=[];
  let drained=false;
  const drain=Promise.withResolvers<void>();
  const reported: string[]=[];
  const running=fixturePool(names,2,async name=>{
    started.push(name);
    if(name==="a-slow") throw new Error("original compiler failure");
    await drain.promise;
    drained=true;
    return {stdout:name,stderr:"",unexpected:0,retainRun:false};
  },result=>reported.push(result.stdout));
  const rejected=assert.rejects(running,/original compiler failure/);
  try {
    await waitFor("both admitted fixture callbacks",()=>started.length===2);
    assert.equal(drained,false,"the second fixture is still held at its event barrier");
  } finally {drain.resolve();await rejected;}
  assert.deepEqual(started,names.slice(0,2));
  assert.equal(drained,true);
  assert.deepEqual(reported,[],"no row after the failed first fixture is reported");
});

test("a complete in-order prefix is reported before the last fixture finishes", async () => {
  const ready=names.map(()=>Promise.withResolvers<void>());
  const reported: string[]=[];
  const running=fixturePool(names,3,async (_name,index)=>{
    await ready[index].promise;
    return {stdout:names[index],stderr:"",unexpected:0,retainRun:false};
  },result=>reported.push(result.stdout));
  const tick=()=>new Promise(resolve=>setImmediate(resolve));
  ready[1].resolve();await tick();assert.deepEqual(reported,[]);
  ready[0].resolve();await tick();assert.deepEqual(reported,names.slice(0,2));
  ready[2].resolve();await running;assert.deepEqual(reported,names);
});

test("the final integrity pass runs once and reacquires tokens after all fixture leases end", async t => {
  const h=harness(t);
  mkdirSync(join(h.root,"bin"));
  writeFileSync(join(h.root,"bin/git"),`#!${process.execPath}
if (process.argv.includes('status')) console.log('?? tests/refusals/a-slow/src/main.ts');
else if (process.argv.includes('rev-parse')) process.exitCode = 128; // each fixture is copied whole
else process.stdout.write(${JSON.stringify(names.map(n=>`${n}/src/main.ts`).join("\0")+"\0")});
`,{mode:0o755});
  writeFileSync(join(h.root,"tooling/conformance/integrity.ts"),`
import {appendFileSync} from 'node:fs';
import {withToken} from '../gate/tokens.mjs';
await withToken(async()=>{appendFileSync(process.env.TRACE,JSON.stringify({stage:'integrity'})+'\\n');},{scope:'step'});
`);
  const observations: any[]=[];
  const pool=createTokenPool({width:1,free:()=>1-pool.total,claim:()=>1,observe:(e: any)=>observations.push(e)});
  await pool.start();t.after(async()=>{pool.close();await pool.closed;});
  const result=await h.run(3,{PATH:`${join(h.root,"bin")}:${fixtureEnvironment(t).PATH}`,
    NTS_GATE_TOKENS:pool.addr,NTS_GATE_STEP:"blockers",NTS_GATE_CASE_COSTS_DIR:join(h.root,"costs")});
  assert.equal(result.status,0,result.stdout+result.stderr);
  assert.equal(observations.filter(e=>e.event==="token.grant").length,4);
  const trace=readFileSync(h.trace,"utf8").trim().split("\n").map(s=>JSON.parse(s));
  assert.equal(trace.filter(e=>e.stage==="integrity").length,1);
  assert.equal(trace.at(-1).stage,"integrity");
  assert.match(result.stdout,/3 fixture\(s\), 3 as expected, 0 needing a person\n  integrity: clean over the 1 uncommitted fixture\(s\)\n$/);
});

test("fixtures queued for a token do not start after an admitted fixture fails", async t => {
  const h=harness(t);
  const pool=createTokenPool({width:1,free:()=>1-pool.total,claim:()=>1});
  await pool.start();t.after(async()=>{pool.close();await pool.closed;});
  const result=await h.run(3,{FAIL_FIXTURE:"a-slow",NTS_GATE_TOKENS:pool.addr,NTS_GATE_STEP:"blockers"});
  assert.notEqual(result.status,0);
  assert.match(result.stderr,/compiler child failed: status=7/);
  assert.doesNotMatch(result.stdout,/fixture\(s\), .* as expected/);
  const starts=readFileSync(h.trace,"utf8").trim().split("\n").map(s=>JSON.parse(s)).filter(e=>e.stage==="start");
  assert.deepEqual(starts.map(e=>e.name),["a-slow"]);
  const kept=readdirSync(join(h.root,"tmp")).find(n=>n.startsWith("nts-blockers-"))!;
  const record=JSON.parse(readFileSync(join(h.root,"tmp",kept,"child-a-slow-0.json"),"utf8"));
  assert.equal(record.status,7);
  assert.match(record.stderr,/original compiler failure/);
});

test("a cancelled token wait leaves a reporting gap even when later fixtures completed", async t => {
  const items=["a-first","b-second","c-gap","d-finished","e-failed"];
  const h=harness(t,items);
  let blocked: import("node:net").Socket | undefined, failureClosed=false;
  const server=createServer(socket=>{
    let text="",parsed=false;
    socket.setEncoding("utf8");
    socket.on("data",chunk=>{
      text+=chunk;
      if(parsed || !text.includes("\n")) return;
      parsed=true;
      const label=text.trim().split(" ").find(word=>word.startsWith('json64:'));assert.ok(label);
      const encoded=label.slice(7);
      const context=JSON.parse(Buffer.from(encoded,"base64url").toString());
      const name=context.project.split("/").at(-2);
      if(name==="c-gap") { blocked=socket;if(failureClosed) socket.write("go\n"); }
      else socket.write("go\n");
      if(name==="e-failed") socket.on("close",()=>{
        failureClosed=true;
        blocked?.write("go\n");
      });
    });
  });
  await new Promise<void>(resolve=>server.listen(0,"127.0.0.1",resolve));
  t.after(()=>{server.close();});
  const address=server.address() as import("node:net").AddressInfo;
  const result=await h.run(5,{FAIL_FIXTURE:"e-failed",FAILURE_WAITS_FOR:"a-first,b-second,d-finished",
    NTS_GATE_TOKENS:`127.0.0.1:${address.port}`,NTS_GATE_STEP:"blockers",NTS_GATE_CASE_COSTS_DIR:join(h.root,"costs")});
  assert.notEqual(result.status,0);
  assert.match(result.stdout,/^  guard ok    a-first\n  guard ok    b-second\n/);
  assert.doesNotMatch(result.stdout,/guard ok    d-finished|fixture\(s\),/);
  const trace=readFileSync(h.trace,"utf8").trim().split("\n").map(s=>JSON.parse(s));
  assert.ok(trace.some(e=>e.name==="d-finished" && e.stage==="end"));
  assert.ok(!trace.some(e=>e.name==="c-gap"),"the cancelled wait did not start compiler work");
});

test("missing worker accounting or a nonzero worker exit fails rather than fabricating fixture counts", async t => {
  const h=harness(t);
  const fake=join(h.root,"worker.mjs");
  writeFileSync(fake,"console.log('partial');\n");
  await assert.rejects(fixtureWorker(fake,"a",h.root),/JSON/);
  writeFileSync(fake,"console.error('original failure');process.exitCode=7;\n");
  await assert.rejects(fixtureWorker(fake,"a",h.root),/exited 7[\s\S]*original failure/);
});
