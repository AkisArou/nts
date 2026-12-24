import {gitArguments} from "./git-arguments/main.ts";
import {copyModuleClosure} from './module-closure-fixture.ts';
import {assignTestValues,fixtureEnvironment} from "./test-environment.ts";
import {oracleWorkspaceEnvironment,privateDependencyCache} from "../differential/oracle-workspace-fixture.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";
import { execFileSync, spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { readProcessStat } from "../differential/process-stat/main.ts";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { pathToFileURL } from "node:url";
import { createServer, type Socket } from "node:net";
import { selectEach, selectRange, selectionInfrastructure, selectorQuestion, unionViews, type RuleView } from "./owed-range.ts";
import {committedChanges,contentChanges} from "./change-paths.ts";
import {infrastructureProbes,INFRASTRUCTURE_PROBE_BOUND_MS,type ProbeResult} from './infrastructure-probe.ts';
import {ToolingInstrumentError} from './step-result.ts';
import {waitFor} from "./test-wait.ts";
import {startTestUnit,testUserManager} from "./test-unit.ts";
import {CgroupObservations} from "./host-observations.ts";
import {COMMAND_IDLE_GUARD_MS} from "./command-liveness.ts";
import {ownMemory} from "./test-memory.ts";
import {toolingSliceArgs} from "./tooling-slice.ts";
import {ownedProcessGroup} from "./process-group.ts";
import {smallSelectorRepository as fixtureRepository} from "./selector-repository-fixture.ts";
import {RUST_SELECTOR_RECORD} from "./rust-selector-record.ts";
import {testScratch} from "./test-scratch.ts";

test('coverage selector keeps its accepted revision and record when main moves',t=>{
  const repo=testScratch(t,'coverage-selector'),env=fixtureEnvironment(t);
  const git=(...args:string[])=>execFileSync('git',gitArguments(args),{cwd:repo,env,encoding:'utf8'}).trim();
  git('init','-q','-b','main');
  mkdirSync(dirname(join(repo,RUST_SELECTOR_RECORD)),{recursive:true});
  writeFileSync(join(repo,RUST_SELECTOR_RECORD),'first record\n');
  git('add','--',RUST_SELECTOR_RECORD);git('commit','-qm','first record');
  const accepted=git('rev-parse','HEAD'),blob=git('rev-parse','HEAD:'+RUST_SELECTOR_RECORD);
  const digest=createHash('sha256').update('first record\n').digest('hex');
  const same=git('commit-tree',git('write-tree'),'-p',accepted,'-m','same record at a new revision');
  assert.equal(git('rev-parse',same+':'+RUST_SELECTOR_RECORD),blob);
  writeFileSync(join(repo,RUST_SELECTOR_RECORD),'second record\n');
  git('add','--',RUST_SELECTOR_RECORD);
  const changed=git('commit-tree',git('write-tree'),'-p',accepted,'-m','new record at a new revision');
  assert.notEqual(git('rev-parse',changed+':'+RUST_SELECTOR_RECORD),blob);
  git('switch','-qc','coverage');
  const script=`
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync,readFileSync} from 'node:fs';
import {join} from 'node:path';
import {withCoverageSelector} from ${JSON.stringify(new URL('./owed-range.ts',import.meta.url).href)};
import {rustSelectorRecordAtBlob} from ${JSON.stringify(new URL('./rust-selector.ts',import.meta.url).href)};
import {describeCoverage} from ${JSON.stringify(new URL('./rust-input-coverage.ts',import.meta.url).href)};
const root=process.cwd();
const next=process.argv[1];
let tree;
const result=withCoverageSelector(root,(trust,acceptedRevision)=>{
  assert.equal(trust.acceptedRustRecordBlob,${JSON.stringify(blob)});
  assert.equal(trust.projectBase.revision,${JSON.stringify(accepted)});
  tree=trust.projectBase.tree;
  if(next)execFileSync('git',['--no-optional-locks','update-ref','refs/heads/main',next]);
  const record=rustSelectorRecordAtBlob(root,trust);
  assert.equal(record.blob,trust.acceptedRustRecordBlob);
  assert.equal(record.sha256,${JSON.stringify(digest)});
  assert.equal(readFileSync(join(tree,${JSON.stringify(RUST_SELECTOR_RECORD)}),'utf8'),'first record\\n');
  return {acceptedRevision,captures:[],missed:[],reached:[],untracked:[],explained:[]};
});
assert.equal(existsSync(tree),false);
process.stdout.write(JSON.stringify({acceptedRevision:result.acceptedRevision,line:describeCoverage(result)[0]}));
`;
  const run=(next='')=>spawnSync(process.execPath,['--input-type=module','-e',script,next],{cwd:repo,env,encoding:'utf8'});
  for(const next of ['',same,changed]){
    const decision=run(next);
    assert.equal(decision.status,0,decision.stderr);
    assert.deepEqual(JSON.parse(decision.stdout),{acceptedRevision:accepted,line:'  Rust selector accepted main at '+accepted});
    assert.equal(git('rev-parse','refs/heads/main'),next||accepted);
    assert.equal(git('for-each-ref','--format=%(refname)','refs/nts-selector/'),'');
    if(next)git('update-ref','refs/heads/main',accepted,next);
  }
  git('update-ref','-d','refs/heads/main',accepted);
  const missing=run();
  assert.equal(missing.status,1,missing.stderr);
  assert.match(missing.stderr,/accepted revision refs\/heads\/main is unavailable/);
  assert.equal(missing.stdout,'');
  git('update-ref','refs/heads/main',accepted);
  // Keep the accepted tree readable while making its immutable record unavailable.
  renameSync(join(repo,'.git/objects',blob.slice(0,2),blob.slice(2)),join(repo,'saved-blob'));
  const unreadable=run();
  assert.equal(unreadable.status,1,unreadable.stderr);
  assert.match(unreadable.stderr,new RegExp('accepted record blob '+blob+' at '+accepted+' is unavailable'));
  assert.equal(unreadable.stdout,'');
});

test('selector questions retain the infrastructure owner bound and classify ordinary exits separately',()=>{
  const requests:{command:string;args:readonly string[]}[]=[];
  const probe=infrastructureProbes((command,args,options)=>{
    assert.equal(options.timeout,INFRASTRUCTURE_PROBE_BOUND_MS);assert.equal(options.killSignal,'SIGKILL');
    requests.push({command,args});
    return {pid:1,status:0,signal:null,stdout:'answer',stderr:'',output:['','answer','']} as ProbeResult;
  });
  assert.equal(selectorQuestion('git',gitArguments(['status']),{purpose:'selector git status',env:{}},probe),'answer');
  assert.deepEqual(requests,[{command:'git',args:gitArguments(['status'])}]);
  const nonzero=infrastructureProbes(()=>({pid:1,status:1,signal:null,stdout:'',stderr:'already removed',output:['','','already removed']} as ProbeResult));
  assert.throws(()=>selectorQuestion('git',gitArguments(['update-ref','-d','ref']),{purpose:'selector compare-and-delete',env:{}},nonzero),error=>{
    assert.equal(selectionInfrastructure(error),false);assert.equal((error as {status:number}).status,1);return true;
  });
});
test('a wedged historical probe is named infrastructure and never a completed selector answer',()=>{
  const timedOut=Object.assign(new Error('supplied wedged self-test'),{code:'ETIMEDOUT'});
  const probe=infrastructureProbes(()=>({pid:1,status:null,signal:'SIGKILL',stdout:'',stderr:'',output:['','',''],error:timedOut} as ProbeResult));
  assert.throws(()=>selectorQuestion(process.execPath,['owed.mjs','--self-test'],{purpose:'historical selector self-test',env:{}},probe),error=>{
    assert.equal(selectionInfrastructure(error),true);assert.match(String(error),/INSTRUMENT historical selector self-test/);
    assert.match(String(error),/300000 ms wedged-probe bound/);return true;
  });
});

const livenessControls={
  busy:'selection survives both former deadlines with a busy candidate',
  interrupted:'Ctrl-C drains both endpoint groups before the selector releases their sources',
  throttled:'selection observes its throttled candidate in a private unit',
  stopped:'selection observes its stopped candidate in a private unit',
  fanoutExit:'selection refuses an ordinary fan-out exit',
} as const;
for(const mode of ['busy','interrupted','throttled','stopped','fanoutExit'] as const)test(livenessControls[mode],async t=>{
  const root=mkdtempSync(join(tmpdir(),'owed-liveness-')),repo=join(root,'repo');
  const ready=join(root,'ready'),baseReady=join(root,'base-ready'),release=join(root,'release');
  const finished=join(root,'finished'),quotaReset=join(root,'quota-reset');
  const clock=join(root,'clock'),ticked=join(root,'ticked'),preload=join(root,'preload.mjs'),atRemoval=join(root,'at-removal');
  const selector=new URL('./owed-range.ts',import.meta.url),unit=`nts-test-selector-${randomUUID()}.scope`;
  const record=JSON.stringify(new URL('./durable-record.ts',import.meta.url).href);
  writeFileSync(clock,'0');
  const suppliedClock=mode==='busy'||mode==='stopped';
  const env=fixtureEnvironment(t,ownMemory(join(root,'observations'),suppliedClock?{clock:{kind:'file',file:clock}}:{}));
  if(mode==='busy'){
    // A native synchronous spawn timer cannot read the supplied clock.
    // Assert that the parent gives the fan-out no native timeout, then drive
    // both liveness sampling and any JavaScript wall timer in the real fan-out.
    writeFileSync(preload,`
import {mock} from 'node:test';
import {readFileSync,watch,writeFileSync} from 'node:fs';
import childProcess from 'node:child_process';
import {syncBuiltinESMExports} from 'node:module';
import {fileURLToPath} from 'node:url';
const selector=fileURLToPath(${JSON.stringify(selector.href)});
if(process.argv[1]===selector&&process.argv[2]==='--endpoints'){
  mock.timers.enable({apis:['setTimeout','setInterval']});
  let previous=0;
  watch(${JSON.stringify(root)},(_event,name)=>{
    if(name!=='clock')return;
    const now=Number(readFileSync(${JSON.stringify(clock)},'utf8'));
    if(now<=previous)return;
    mock.timers.tick(now-previous);
    previous=now;
    writeFileSync(${JSON.stringify(ticked)},String(now));
  }).unref();
}else{
  const spawn=childProcess.spawnSync;
  childProcess.spawnSync=(file,args,options)=>{
    if(file===process.execPath&&args?.[0]===selector&&args[1]==='--endpoints'&&options?.timeout>0)
      throw Error('selector fan-out has a native wall deadline');
    return spawn(file,args,options);
  };
  syncBuiltinESMExports();
}
`);
  }else if(mode==='fanoutExit'){
    writeFileSync(preload,`
import {fileURLToPath} from 'node:url';
if(process.argv[1]===fileURLToPath(${JSON.stringify(selector.href)})&&process.argv[2]==='--endpoints'){
  process.stderr.write('supplied fan-out failure\\n');
  process.exitCode=1;
}
`);
  }else if(mode==='interrupted'){
    writeFileSync(preload,`
import fs from 'node:fs';
import {syncBuiltinESMExports} from 'node:module';
import {dirname} from 'node:path';
import {readProcessStat} from ${JSON.stringify(new URL('../differential/process-stat/main.ts',import.meta.url).href)};
import {durableRecord} from ${record};
const paths=${JSON.stringify([baseReady,ready])};
const remove=fs.rmSync;
fs.rmSync=(path,options)=>{
  if(paths.every(file=>fs.existsSync(file))){
    const workers=paths.map(file=>JSON.parse(fs.readFileSync(file,'utf8')));
    if(path===dirname(workers[0].tree)){
      const live=workers.flatMap(({pid,helper})=>[pid,helper]).filter(pid=>readProcessStat(pid)?.live);
      durableRecord(${JSON.stringify(atRemoval)},live);
    }
  }
  return remove(path,options);
};
syncBuiltinESMExports();
`);
  }
  if(mode==='busy'||mode==='interrupted'||mode==='fanoutExit'){
    assignTestValues(env,{NODE_OPTIONS:'--import='+pathToFileURL(preload).href});
  }
  const control=(...args:string[])=>{
    const result=testUserManager('systemctl',args,{env});assert.equal(result.status,0,result.stderr);return result.stdout.trim();
  };
  t.after(()=>{
    try { testUserManager('systemctl',['stop',unit],{env}); }
    finally { rmSync(root,{recursive:true,force:true}); }
  });
  const putClock=(now:number)=>{
    writeFileSync(clock+'.next',String(now));renameSync(clock+'.next',clock);
  };
  const git=(...args:string[])=>execFileSync('git',gitArguments(args),{cwd:repo,env,encoding:'utf8',stdio:['ignore','pipe','pipe']}).trim();
  const policy=join(repo,'tooling/gate/owed.mjs');
  mkdirSync(dirname(policy),{recursive:true});
  const rules=`
export const selfTest=()=>null;
export const owed=()=>[{name:'control',paths:[],steps:['tooling'],arms:[]}];
export const gateSteps=rules=>rules.flatMap(rule=>rule.steps);
export const allSteps=()=>['tooling'];
`;
  const worker=(file:string)=>`
import {existsSync,writeFileSync} from 'node:fs';
import {spawn} from 'node:child_process';
import {durableRecord} from ${record};
const helper=${mode==='interrupted'?`spawn(process.execPath,['-e',${JSON.stringify("for (;;) {}")}],{stdio:'ignore'})`:'undefined'};
durableRecord(${JSON.stringify(file)},{pid:process.pid,fanout:process.ppid,helper:helper?.pid,tree:process.cwd()});
${mode==='stopped'?"process.kill(process.pid,'SIGSTOP');":`while(!existsSync(${JSON.stringify(release)})){}`}
${mode==='throttled'?`writeFileSync(${JSON.stringify(finished)},'finished');
while(!existsSync(${JSON.stringify(quotaReset)})){}`:''}
`;
  writeFileSync(policy,rules+(mode==='interrupted'?worker(baseReady):''));
  git('init','-qb','main');git('add','.');git('commit','-qm','base');const base=git('rev-parse','HEAD');
  writeFileSync(policy,rules+worker(ready));
  git('add','.');git('commit','-qm','candidate');const tip=git('rev-parse','HEAD');
  const script=`
import {selectRange,selectionInfrastructure} from ${JSON.stringify(selector.href)};
try{process.stdout.write(JSON.stringify(selectRange(process.cwd(),process.argv[1]).checks.steps));}
catch(error){process.stderr.write(String(error)+'\\n');process.exitCode=selectionInfrastructure(error)?75:1;}
`;
  const {child,ended,stopped}=startTestUnit(['--scope','--collect','--quiet',`--unit=${unit}`,...toolingSliceArgs(env,'agent'),
    '--','taskset','-c','0-3,6-31',process.execPath,'--input-type=module','-e',script,`${base}..${tip}`],{env,cwd:repo,detached:mode==='interrupted'});
  const foreground=mode==='interrupted'?ownedProcessGroup(child):undefined;
  const wait={stopped};
  const receipt=(file:string)=>JSON.parse(readFileSync(file,'utf8')) as {pid:number;fanout:number;helper?:number;tree:string};
  await waitFor('candidate endpoint reports its PID',()=>existsSync(ready),wait);
  const tipWorker=receipt(ready);
  if(mode==='fanoutExit'){
    writeFileSync(release,'release');
    const result=await ended;
    assert.equal(result.status,1,result.stderr);
    assert.match(result.stderr,/selector endpoints exited 1: supplied fan-out failure/);
    assert.equal(result.stdout,'');
    return;
  }
  if(mode==='interrupted'){
    await waitFor('base endpoint reports its PID',()=>existsSync(baseReady),wait);
    const workers=[receipt(baseReady),tipWorker];
    assert.ok(foreground);
    for(const worker of workers){
      const stat=readProcessStat(worker.pid),helper=readProcessStat(worker.helper!);
      assert.ok(stat?.live&&helper?.live,'both workers and their pipe-free children are live');
      assert.equal(stat.group,worker.pid,'the endpoint is detached from the foreground');
      assert.equal(helper.group,worker.pid);
      assert.equal(readProcessStat(worker.fanout)?.group,foreground.pid,'Ctrl-C reaches the fan-out through the foreground group');
      assert.ok(existsSync(worker.tree));
    }
    assert.equal(git('for-each-ref','--format=%(refname)','refs/nts-selector/').split('\n').length,2);
    foreground.signal('SIGINT');
    const result=await ended;
    assert.equal(result.status,130,result.stderr);
    assert.deepEqual(JSON.parse(readFileSync(atRemoval,'utf8')),[],'both groups had drained when source removal began');
    for(const worker of workers){
      assert.ok(!readProcessStat(worker.pid)?.live&&!readProcessStat(worker.helper!)?.live,'endpoint and child drained before the caller returned');
      assert.ok(!existsSync(worker.tree),'selector tree released');
    }
    assert.equal(git('for-each-ref','--format=%(refname)','refs/nts-selector/'),'','selector pins released');
    return;
  }
  if(mode==='stopped'){
    await waitFor('candidate endpoint enters SIGSTOP',()=>readProcessStat(tipWorker.pid)?.state==='T',wait);
    // A first sample can still collect CPU spent before SIGSTOP.
    let now=0;
    await waitFor('selection reports the stopped endpoint',()=>{
      if(stopped())return true;
      putClock(now+=COMMAND_IDLE_GUARD_MS);
      return false;
    },{timeoutMs:30_000});
    const result=await ended;
    assert.equal(result.status,75,result.stderr);
    assert.match(result.stderr,new RegExp(`selector endpoint ${tip}.*hung.*no output, process-group CPU activity or busy thread`));
    assert.ok(!readProcessStat(tipWorker.pid)?.live,'the named endpoint has been drained');
    return;
  }
  if(mode==='busy'){
    for(const now of [300_000,360_000]){
      putClock(now);
      await waitFor(`fan-out samples the supplied clock at ${now} ms`,()=>existsSync(ticked)&&readFileSync(ticked,'utf8')===String(now),wait);
    }
    writeFileSync(release,'release');
  }else{
    const unavailable=`cpu controller unavailable for ${unit}`;
    const quota=testUserManager('systemctl',['set-property','--runtime',unit,'CPUQuota=0.1%'],{env});
    assert.equal(quota.status,0,`${unavailable}: ${quota.stderr.trim()}`);
    const group=control('show',unit,'--property=ControlGroup','--value'),cgroup=new CgroupObservations();
    const throttles=()=>Number(/^nr_throttled (\d+)$/m.exec(cgroup.text(group,'cpu.stat'))?.[1]);
    let before=Number.NaN;
    await waitFor(unavailable,()=>{
      before=throttles();
      return Number.isFinite(before);
    },{...wait,timeoutMs:30_000});
    await waitFor('the kernel throttles the selector unit',()=>throttles()>before,wait);
    writeFileSync(release,'release');
    await waitFor('candidate reaches the quota reset barrier',()=>existsSync(finished),wait);
    control('set-property','--runtime',unit,'CPUQuota=');
    writeFileSync(quotaReset,'reset');
  }
  const result=await ended;
  assert.equal(result.status,0,result.stderr);assert.deepEqual(JSON.parse(result.stdout),['tooling']);
});
test('content precision may fall back on an ordinary missing answer but never on a failed observation',()=>{
  const change={path:'input.ts',added:false,deleted:false};
  const unavailable=infrastructureProbes(()=>({pid:1,status:1,signal:null,stdout:'',stderr:'missing',output:['','','missing']} as ProbeResult));
  assert.deepEqual(contentChanges('/owned',[change],'before','after',request=>unavailable({...request,env:{}})),[change]);
  const broken=()=>{throw new ToolingInstrumentError('tooling-setup','named content observation unavailable');};
  assert.throws(()=>contentChanges('/owned',[change],'before','after',broken),/named content observation unavailable/);
});
test('an unrelated typed instrumentation failure keeps its existing selection classification',()=>{
  assert.equal(selectionInfrastructure(new ToolingInstrumentError('tooling-setup','unrelated reader observation failed')),false);
  assert.equal(selectionInfrastructure(new ToolingInstrumentError('tooling-cleanup','Cargo configuration: unrelated cleanup')),false);
});
test("committed paths preserve spaces, Unicode, tabs and line breaks across a rename",t=>{
  const repo=mkdtempSync(join(tmpdir(),"owed-paths-"));t.after(()=>rmSync(repo,{recursive:true,force:true}));
  const env={...fixtureEnvironment(t),GIT_AUTHOR_NAME:"t",GIT_AUTHOR_EMAIL:"t@t",GIT_COMMITTER_NAME:"t",GIT_COMMITTER_EMAIL:"t@t"};
  const git=(...args:string[])=>execFileSync("git",gitArguments(args),{cwd:repo,env,encoding:"utf8",stdio:["ignore","pipe","pipe"]}).trim();
  const before="before space Ɤ\tline\nbreak.ts",after="after space Ɤ\tline\nbreak.ts";
  git("init","-qb","main");writeFileSync(join(repo,before),"export const n=1;\n");git("add","--",before);git("commit","-qm","before");
  const base=git("rev-parse","HEAD");git("mv","--",before,after);git("commit","-qm","rename");
  assert.deepEqual(committedChanges(repo,base,"HEAD"),[{path:before,added:false,deleted:true},{path:after,added:true,deleted:false}]);
});
const view = (steps: string[] | "all", interop: string | null, doctests: string | null, catalogue = ["build", "interop", "doctests"]): RuleView =>
  ({ revision: "0".repeat(40), checks: { steps, interop, doctests }, catalogue, rules: [] });

test("scope union keeps both project/crate subsets and either whole-step obligation", () => {
  const a = view(["interop", "doctests"], "alpha", "nts-core");
  const b = view(["interop", "doctests"], "beta", "nts-cli");
  for (const pair of [[a, b], [b, a]]) {
    const got = unionViews(pair);
    assert.deepEqual(new Set(got.interop!.split(" ")), new Set(["alpha", "beta"]));
    assert.deepEqual(new Set(got.doctests!.split(" ")), new Set(["nts-core", "nts-cli"]));
  }
  for (const pair of [[a, view(["interop", "doctests"], null, null)], [view(["interop", "doctests"], null, null), a]]) {
    assert.equal(unionViews(pair).interop, null);
    assert.equal(unionViews(pair).doctests, null);
  }
});

test("a removed step remains an obligation without a declared successor", () => {
  assert.throws(() => unionViews([view("all", null, null, ["build", "retired"]), view("all", null, null, ["build"])]),
    /step retired is owed by main's rules and removed by this change with no declared successor/);
});

test("the tip's declared split carries every base obligation to its current steps", () => {
  const base = view(["typescript-cases"], null, null, ["typescript-cases"]);
  const tip = { ...view([], null, null, ["typescript-c", "typescript-llvm", "typescript-jvm"]),
    successors: { "typescript-cases": { steps: ["typescript-c", "typescript-llvm", "typescript-jvm"] } } };
  assert.deepEqual(unionViews([base, tip]).steps, ["typescript-c", "typescript-llvm", "typescript-jvm"]);
  assert.equal(unionViews([{ ...base, checks: { ...base.checks, steps: "all" } }, tip]).steps, "all");
  assert.throws(() => unionViews([{ ...base, successors: tip.successors }, { ...tip, successors: undefined }]),
    /no declared successor/, "the base cannot authorize a tip's removal");
});

test("an explicit retirement needs a reason and invalid successor targets are refused", () => {
  const base = view(["retired"], null, null, ["retired"]);
  const tip = view(["build"], null, null, ["build"]);
  assert.deepEqual(unionViews([base, { ...tip, successors: { retired: { steps: [], reason: "covered outside this gate" } } }]).steps, ["build"]);
  for (const successors of [{ retired: { steps: [] } }, { retired: { steps: ["missing"] } }, { build: { steps: ["build"] } }]) {
    assert.throws(() => unionViews([base, { ...tip, successors }]), /successor|retirement/);
  }
});

test("a successor's project or crate scope is whole even beside narrower current selection", () => {
  const base = view(["old"], "unrelated", "unrelated", ["old"]);
  const tip = { ...view(["interop", "doctests"], "selected", "selected"),
    successors: { old: { steps: ["interop", "doctests"] } } };
  const got = unionViews([base, tip]);
  assert.equal(got.interop, null);
  assert.equal(got.doctests, null);
});

test("immutable endpoint selection carries the tip's successor table and rejects undeclared deletion", t => {
  const repo = mkdtempSync(join(tmpdir(), "owed-successors-"));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const env = { ...fixtureEnvironment(t), GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" };
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: repo, env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
  const file = join(repo, "tooling/gate/owed.mjs");
  mkdirSync(dirname(file), { recursive: true });
  const policy = (steps: string[], successors?: unknown) => `
export const allSteps=()=>${JSON.stringify(steps)};
export const selfTest=()=>null;
export const owed=()=>[{name:'control',paths:[],steps:allSteps(),arms:[]}];
export const gateSteps=rules=>rules.flatMap(rule=>rule.steps);
${successors === undefined ? "" : `export const STEP_SUCCESSORS=${JSON.stringify(successors)};`}\n`;
  writeFileSync(file, policy(["typescript-cases"]));
  git("init", "-qb", "main"); git("add", "."); git("commit", "-qm", "base");
  const base = git("rev-parse", "HEAD"), steps = ["typescript-c", "typescript-llvm", "typescript-jvm"];
  const successors = { "typescript-cases": { steps } };
  writeFileSync(file, policy(steps, successors)); git("add", "."); git("commit", "-qm", "split");
  const split = selectRange(repo, `${base}..HEAD`);
  assert.deepEqual(split.checks.steps, steps);
  assert.deepEqual(split.views[1].successors, successors);
  writeFileSync(file, policy(steps)); git("add", "."); git("commit", "-qm", "undeclared removal");
  assert.throws(() => selectRange(repo, `${base}..HEAD`), /step typescript-cases is owed by main's rules and removed by this change with no declared successor/);
});

test("historical rules receive the same committed changes without modern metadata exports", t => {
  const repo=mkdtempSync(join(tmpdir(),"owed-legacy-"));
  t.after(()=>rmSync(repo,{recursive:true,force:true}));
  mkdirSync(join(repo,"tooling/gate"),{recursive:true});
  const env={...fixtureEnvironment(t),GIT_AUTHOR_NAME:"test",GIT_AUTHOR_EMAIL:"test@example.invalid",GIT_COMMITTER_NAME:"test",GIT_COMMITTER_EMAIL:"test@example.invalid"};
  const git=(...args:string[])=>execFileSync("git",gitArguments(args),{cwd:repo,env,encoding:"utf8",stdio:["ignore","pipe","pipe"]}).trim();
  const code=`export const owed=changes=>[{name:"legacy",paths:changes.map(c=>c.path),steps:changes.length?["tests"]:[],arms:[]}];
export const gateSteps=rules=>rules.flatMap(r=>r.steps);
export const allSteps=()=>["tests","tooling"];
if(process.argv.includes("--self-test"))console.log("legacy self-test passed");\n`;
  const file=join(repo,"tooling/gate/owed.mjs");
  writeFileSync(file,code);git("init","-qb","main");git("add",".");git("commit","-qm","legacy base");
  const base=git("rev-parse","HEAD");
  writeFileSync(file,code.replace('?["tests"]','?["tooling"]'));
  git("add",".");git("commit","-qm","legacy candidate");
  const got=selectRange(repo,`${base}..HEAD`);
  assert.deepEqual(got.checks.steps,["tests","tooling"]);
});

test('the tip receives the committed base source for removed Program matches, independently of working dirt',t=>{
  const repo=mkdtempSync(join(tmpdir(),'owed-project-base-'));t.after(()=>rmSync(repo,{recursive:true,force:true}));
  const env={...fixtureEnvironment(t),GIT_AUTHOR_NAME:'test',GIT_AUTHOR_EMAIL:'test@example.invalid',GIT_COMMITTER_NAME:'test',GIT_COMMITTER_EMAIL:'test@example.invalid'};
  const git=(...args:string[])=>execFileSync('git',gitArguments(args),{cwd:repo,env,encoding:'utf8',stdio:['ignore','pipe','pipe']}).trim();
  mkdirSync(join(repo,'tooling/gate'),{recursive:true});
  writeFileSync(join(repo,'tooling/gate/owed.mjs'),`import {existsSync,readFileSync} from 'node:fs';import {join} from 'node:path';
export const selfTest=()=>null;export const allSteps=()=>['profile'];export const SELECTOR_POLICY_DATA=[];
export const owed=(changes,options)=>{
  const source=options.projectBase;if(!source)throw Error('missing committed project base');
  const before=readFileSync(join(source.tree,'gone.ts'),'utf8');if(before!=='committed base')throw Error('wrong base source');
  const after=existsSync('gone.ts')?readFileSync('gone.ts','utf8'):null;
  return before===after?[]:[{name:'project base control',paths:changes.map(row=>row.path),steps:['profile'],arms:[]}];
};export const gateSteps=rules=>rules.flatMap(row=>row.steps);`);
  writeFileSync(join(repo,'gone.ts'),'committed base');git('init','-qb','main');git('add','.');git('commit','-qm','base project');
  const base=git('rev-parse','HEAD');git('rm','gone.ts');git('commit','-qm','remove a matched root');const tip=git('rev-parse','HEAD');
  const selected=selectRange(repo,`${base}..${tip}`);
  assert.deepEqual(selected.views[0]!.checks.steps,[]);
  assert.deepEqual(selected.views[1]!.checks.steps,['profile'],'the tip itself compares against the base, rather than relying on union');
  writeFileSync(join(repo,'gone.ts'),'uncommitted caller bytes');
  assert.deepEqual(selectRange(repo,`${base}..${tip}`).checks,selected.checks);
});

test('the current endpoint parent refuses historical Cargo configuration before entry and after drain',t=>{
  const root=mkdtempSync(join(tmpdir(),'owed-historical-cargo-')),tree=join(root,'repo'),bin=join(root,'bin'),home=join(root,'cargo-home');
  t.after(()=>rmSync(root,{recursive:true,force:true}));
  for(const path of [join(tree,'tooling/gate'),bin,home])mkdirSync(path,{recursive:true});
  const marker=join(root,'cargo-started'),policy=join(tree,'tooling/gate/owed.mjs');
  writeFileSync(join(bin,'cargo'),`#!${process.execPath}\nrequire('node:fs').writeFileSync(${JSON.stringify(marker)},'completed');\n`,{mode:0o755});
  const code=`import {spawnSync} from 'node:child_process';\nimport {mkdirSync,writeFileSync} from 'node:fs';
export const crates=()=>{const ran=spawnSync('cargo',['metadata']);if(ran.status!==0)throw Error('historical metadata failed');return [];};
export const selfTest=()=>null;export const allSteps=()=>['tooling'];
export const owed=()=>[{name:'legacy',paths:[],steps:['tooling'],arms:[]}];
CONFIG
export const gateSteps=rules=>rules.flatMap(rule=>rule.steps);\n`;
  writeFileSync(join(tree,'Cargo.toml'),'[workspace]\n');writeFileSync(policy,code.replace('CONFIG',''));
  const env={...fixtureEnvironment(t,{CARGO_HOME:home,PATH:bin+':'+process.env.PATH}),GIT_AUTHOR_NAME:'t',GIT_AUTHOR_EMAIL:'t@t',GIT_COMMITTER_NAME:'t',GIT_COMMITTER_EMAIL:'t@t'};
  const git=(...args:string[])=>execFileSync('git',gitArguments(args),{cwd:tree,env,encoding:'utf8'}).trim();
  const commit=()=>{git('add','.');git('commit','-qm','historical fixture');return git('rev-parse','HEAD');};
  git('init','-qb','main');const base=commit();
  const script=`import {selectRange,selectionInfrastructure} from ${JSON.stringify(new URL('./owed-range.ts',import.meta.url).href)};
try{console.log(JSON.stringify(selectRange(process.argv[1],process.argv[2]).checks));}catch(error){console.error(String(error));process.exitCode=selectionInfrastructure(error)?75:1;}`;
  const invoke=(revision:string)=>spawnSync(process.execPath,['--input-type=module','-e',script,tree,revision+'..'+revision],{cwd:tree,env,encoding:'utf8'});
  const clean=invoke(base);assert.equal(clean.status,0,clean.stdout+clean.stderr);assert.equal(readFileSync(marker,'utf8'),'completed');rmSync(marker);
  const config=join(tree,'.cargo/config.toml');mkdirSync(dirname(config));writeFileSync(config,'[env]\nENDPOINT_POISON="present"\n');
  const before=invoke(commit());assert.equal(before.status,75,before.stdout+before.stderr);assert.ok(before.stderr.includes('.cargo/config.toml'),before.stderr);
  assert.equal(existsSync(marker),false,'the current parent refuses before historical metadata starts');git('rm','-q','.cargo/config.toml');
  writeFileSync(policy,code.replace('CONFIG',`process.once('beforeExit',()=>{mkdirSync('.cargo',{recursive:true});writeFileSync('.cargo/config.toml','');});`));
  const after=invoke(commit());assert.equal(readFileSync(marker,'utf8'),'completed');assert.equal(after.status,75,after.stdout+after.stderr);assert.ok(after.stderr.includes('.cargo/config.toml'),after.stderr);
});

test("range registries are private, borrow pinned objects, and disappear after success or failure",t=>{
  const directory=mkdtempSync(join(tmpdir(),"owed-private-registry-")),repo=join(directory,"repo"),report=join(directory,"report.jsonl");
  t.after(()=>rmSync(directory,{recursive:true,force:true}));
  const env={...fixtureEnvironment(t),GIT_AUTHOR_NAME:"t",GIT_AUTHOR_EMAIL:"t@t",GIT_COMMITTER_NAME:"t",GIT_COMMITTER_EMAIL:"t@t"};
  mkdirSync(join(repo,"tooling/gate"),{recursive:true});
  const git=(...args:string[])=>execFileSync("git",gitArguments(args),{cwd:repo,env,encoding:"utf8",stdio:["ignore","pipe","pipe"]}).trim();
  const policy=`import {execFileSync} from 'node:child_process';
import {appendFileSync,readFileSync} from 'node:fs';
const git=(...args)=>execFileSync('git',['--no-optional-locks',...args],{encoding:'utf8',stdio:['ignore','pipe','pipe']}).trim();
const common=git('rev-parse','--path-format=absolute','--git-common-dir');
appendFileSync(${JSON.stringify(report)},JSON.stringify({common,revision:git('rev-parse','HEAD'),objects:git('count-objects','-v'),pins:execFileSync('git',['--no-optional-locks','-C',${JSON.stringify(repo)},'for-each-ref','--format=%(refname) %(objectname)','refs/nts-selector/'],{encoding:'utf8'})})+'\\n');
export const selfTest=()=>readFileSync('mode','utf8')==='fail'?'intentional policy failure':null;
export const owed=()=>[{name:'control',paths:[],steps:['tooling'],arms:[]}];
export const gateSteps=rules=>rules.flatMap(rule=>rule.steps);
export const allSteps=()=>['tooling'];\n`;
  writeFileSync(join(repo,"tooling/gate/owed.mjs"),policy);writeFileSync(join(repo,"mode"),"healthy");
  git("init","-qb","main");git("add",".");git("commit","-qm","base");const base=git("rev-parse","HEAD");
  writeFileSync(join(repo,"candidate"),"candidate\n");git("add","candidate");git("commit","-qm","candidate");
  const healthy=git("rev-parse","HEAD");
  writeFileSync(join(repo,"mode"),"fail");git("add","mode");git("commit","-qm","policy failure");
  const failed=git("rev-parse","HEAD");
  assert.deepEqual(selectRange(repo,`${base}..${healthy}`).checks.steps,["tooling"],"healthy source control");
  writeFileSync(report,"");
  const boot=readFileSync("/proc/sys/kernel/random/boot_id","utf8").trim().replaceAll("-","");
  const start=String(readProcessStat(process.pid)!.started);
  const stale=`refs/nts-selector/${process.pid}-0-${boot}-expired/base`,live=`refs/nts-selector/${process.pid}-${start}-${boot}-control/base`;
  git("update-ref",stale,base);git("update-ref",live,base);
  // A different process may have created gitdir before commondir. Keep that
  // exact intermediate registry entry present for the whole selection.
  const incomplete=join(repo,".git/worktrees/half-written");mkdirSync(incomplete,{recursive:true});
  writeFileSync(join(incomplete,"gitdir"),join(directory,"other/.git")+"\n");
  const marker=readFileSync(join(incomplete,"gitdir"),"utf8");
  assert.deepEqual(selectRange(repo,`${base}..${healthy}`).checks.steps,["tooling"]);
  assert.throws(()=>selectRange(repo,`${base}..${failed}`),/intentional policy failure/);
  const rows=readFileSync(report,"utf8").trim().split("\n").map(line=>JSON.parse(line));
  assert.equal(rows.length,4,"both endpoint imports on success and policy failure");
  for(const row of rows){
    assert.notEqual(row.common,join(repo,".git"));
    assert.match(row.objects,/^count: 0$/m);assert.match(row.objects,/^in-pack: 0$/m);
    assert.ok(row.pins.split("\n").some(line=>line.endsWith(` ${row.revision}`)),"borrowed revision has a live source pin");
    assert.equal(row.pins.includes(stale),false,"reused PID does not preserve an abandoned pin");
    assert.ok(row.pins.includes(live),"another live owner's pin is retained");
    assert.equal(existsSync(dirname(row.common)),false,"owned range and private registry cleaned");
  }
  assert.equal(git("for-each-ref","--format=%(refname)","refs/nts-selector/"),live,"only the other live owner's pin remains");
  git("update-ref","-d",live);
  assert.equal(readFileSync(join(incomplete,"gitdir"),"utf8"),marker,"source's in-progress entry left intact");
  assert.equal(existsSync(join(incomplete,"commondir")),false);
});

test("concurrent range preflights collect the same stale pin and only their own trees", async t => {
  const directory=mkdtempSync(join(tmpdir(),"owed-concurrent-")),repo=join(directory,"repo");
  const sockets=new Set<Socket>(),seen:string[]=[];
  let pair:Socket[]=[],collections:Socket[]=[],aborted=false;
  const server=createServer(socket=>{
    sockets.add(socket);socket.on("close",()=>sockets.delete(socket));
    let input="";
    socket.on("data",bytes=>{
      input+=bytes;
      if(!input.endsWith("\n"))return;
      const message=JSON.parse(input);
      if(message?.collection){
        collections.push(socket);
        if(collections.length===2){for(const waiting of collections)waiting.end("release\n");collections=[];}
        return;
      }
      seen.push(message);pair.push(socket);
      // Both real endpoint imports must be live before either may proceed.
      if(pair.length===2||aborted){for(const waiting of pair)waiting.end("release\n");pair=[];}
    });
  });
  const children:ReturnType<typeof spawn>[]=[];
  t.after(async()=>{
    for(const socket of sockets)socket.destroy();
    for(const child of children)if(child.exitCode===null)child.kill();
    await Promise.all(children.map(child=>child.exitCode!==null?Promise.resolve():new Promise<void>(done=>child.once("close",()=>done()))));
    await new Promise<void>(done=>server.close(()=>done()));
    rmSync(directory,{recursive:true,force:true});
  });
  await new Promise<void>((done,reject)=>{server.once("error",reject);server.listen(0,"127.0.0.1",()=>done());});
  const address=server.address();assert.ok(address&&typeof address!=="string");
  const env={...fixtureEnvironment(t),HOME:join(directory,"home"),OWED_TEST_BARRIER_PORT:String(address.port),GIT_AUTHOR_NAME:"t",GIT_AUTHOR_EMAIL:"t@t",GIT_COMMITTER_NAME:"t",GIT_COMMITTER_EMAIL:"t@t"};
  mkdirSync(join(repo,"tooling/gate"),{recursive:true});
  writeFileSync(join(repo,"tooling/gate/owed.mjs"),`
import {createConnection} from "node:net";
await new Promise((done,reject)=>{
 const socket=createConnection({host:"127.0.0.1",port:Number(process.env.OWED_TEST_BARRIER_PORT)});
 socket.once("error",reject);socket.once("connect",()=>socket.write(JSON.stringify(process.cwd())+"\\n"));
 socket.once("data",()=>socket.end());socket.once("close",done);
});
export const selfTest=()=>null;
export const owed=()=>[{name:"control",paths:[],steps:["tooling"],arms:[]}];
export const gateSteps=rules=>rules.flatMap(rule=>rule.steps);
export const allSteps=()=>["tooling"];
`);
  const git=(...args:string[])=>execFileSync("git",gitArguments(args),{cwd:repo,env,encoding:"utf8",stdio:["ignore","pipe","pipe"]}).trim();
  git("init","-qb","main");git("add",".");git("commit","-qm","base");const base=git("rev-parse","HEAD");
  writeFileSync(join(repo,"candidate"),"candidate\n");git("add","candidate");git("commit","-qm","candidate");
  const boot=readFileSync("/proc/sys/kernel/random/boot_id","utf8").trim().replaceAll("-","");
  const stale=`refs/nts-selector/${process.pid}-0-${boot}-concurrent/base`;
  git("update-ref",stale,base);
  const actual=execFileSync("sh",["-c","command -v git"],{env:fixtureEnvironment(t),encoding:"utf8"}).trim(),bin=join(directory,"bin"),deletions=join(directory,"deletions.jsonl");mkdirSync(bin);
  writeFileSync(join(bin,"git"),`#!${process.execPath}
import {spawnSync} from 'node:child_process';import {appendFileSync} from 'node:fs';import {createConnection} from 'node:net';
const forwarded=process.argv.slice(2),args=forwarded[0]==='--no-optional-locks'?forwarded.slice(1):forwarded;
const result=spawnSync(${JSON.stringify(actual)},forwarded,{encoding:'utf8'});
if(process.env.OWED_TEST_COLLECT==='1'&&args[0]==='for-each-ref'&&args.at(-1)==='refs/nts-selector/')await new Promise((done,reject)=>{
 const socket=createConnection({host:'127.0.0.1',port:Number(process.env.OWED_TEST_BARRIER_PORT)});
 socket.once('error',reject);socket.once('connect',()=>socket.write(JSON.stringify({collection:true})+'\\n'));socket.once('data',()=>socket.end());socket.once('close',done);
});
if(args[0]==='update-ref'&&args[1]==='-d'&&args[2]===${JSON.stringify(stale)})appendFileSync(${JSON.stringify(deletions)},JSON.stringify({args,status:result.status})+'\\n');
process.stdout.write(result.stdout??'');process.stderr.write(result.stderr??'');process.exitCode=result.status??1;
`);chmodSync(join(bin,"git"),0o755);env.PATH=`${bin}:${env.PATH}`;
  const script=`import {selectRange} from ${JSON.stringify(new URL("./owed-range.ts",import.meta.url).href)};console.log(JSON.stringify(selectRange(process.argv[1],process.argv[2]).checks));`;
  const run=()=>{
    const child=spawn(process.execPath,["--input-type=module","-e",script,repo,`${base}..HEAD`],{env:{...env,OWED_TEST_COLLECT:"1"},stdio:["ignore","pipe","pipe"]});children.push(child);
    let out="",err="";child.stdout!.on("data",bytes=>out+=bytes);child.stderr!.on("data",bytes=>err+=bytes);
    return new Promise<{code:number|null,out:string,err:string}>((done,reject)=>{
      child.once("error",reject);child.once("close",code=>{
        if(code!==0){aborted=true;for(const socket of sockets)socket.end("release\n");pair=[];}
        done({code,out,err});
      });
    });
  };
  const results:Awaited<ReturnType<typeof run>>[]=[];
  const pending=[run(),run()].map(result=>result.then(value=>{results.push(value);}));
  await waitFor("both concurrent selector preflights to finish",()=>results.length===2);
  await Promise.all(pending);
  for(const result of results){assert.equal(result.code,0,result.err);assert.deepEqual(JSON.parse(result.out).steps,["tooling"]);}
  assert.equal(seen.length,4,"both selectors evaluate both real endpoint trees");
  assert.equal(new Set(seen.map(path=>basename(path))).size,4,`shared registry basenames: ${JSON.stringify(seen)}`);
  const removed=readFileSync(deletions,"utf8").trim().split("\n").map(line=>JSON.parse(line));
  assert.equal(removed.length,2,"both selectors collected the same enumerated ref");
  assert.ok(removed.every(row=>row.args[3]===base),"both deletions compare the enumerated old value");
  assert.equal(removed.filter(row=>row.status!==0).length,1,"one compare-and-delete observes the already removed ref");
  assert.equal(git("for-each-ref","--format=%(refname)","refs/nts-selector/"),"");
  assert.equal(git("worktree","list","--porcelain").split("\n").filter(line=>line.startsWith("worktree ")).length,1,"neither preflight leaves a registered endpoint");
});

test("a rule cannot narrow its own committed range and dirty policy cannot alter it", async t => {
  const directory = mkdtempSync(join(tmpdir(), "owed-range-test-"));
  const repo = join(directory, basename(directory)+"-repo");
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const env = { ...fixtureEnvironment(t), GIT_AUTHOR_NAME: "test", GIT_AUTHOR_EMAIL: "test@example.invalid", GIT_COMMITTER_NAME: "test", GIT_COMMITTER_EMAIL: "test@example.invalid" };
  for (const key of Object.keys(env)) if (key.startsWith("GIT_") && !/GIT_(AUTHOR|COMMITTER)_/.test(key)) delete env[key];
  const git = (...args: string[]) => execFileSync("git", gitArguments(["-c","core.hooksPath=/dev/null",...args]), { cwd: repo, env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
  const {env:installation}=fixtureRepository(t,repo,env);
  const base = git("rev-parse", "HEAD");
  const policy = join(repo, "tooling/gate/owed.mjs");
  const original = readFileSync(policy, "utf8");
  assert.ok(original.includes("export const RULES = ["));
  writeFileSync(policy, original.replace("export const RULES = [", `export const RULES = [
    {name:"the newly classified path",when:p=>p==="new-area/control.dat",steps:["tooling"],arms:[]},`));
  mkdirSync(join(repo, "new-area"));
  writeFileSync(join(repo, "new-area/control.dat"), "new compiled input\n");
  git("add", "tooling/gate/owed.mjs", "new-area/control.dat");
  git("commit", "-qm", "classify a previously unmatched path");
  const tip = git("rev-parse", "HEAD");
  const selected = selectRange(repo, `${base}..${tip}`, installation);
  assert.equal(selected.rustRecords,undefined,'no Rust selector record is consulted');
  const expanded = (v: RuleView) => v.checks.steps === "all" ? v.catalogue : v.checks.steps;
  const oldOnly = expanded(selected.views[0]).filter(s => !expanded(selected.views[1]).includes(s));
  assert.ok(oldOnly.length > 0, "the candidate-only control must really narrow the old obligations");
  const joined = selected.checks.steps === "all" ? selected.views[1].catalogue : selected.checks.steps;
  for (const step of oldOnly) assert.ok(joined.includes(step), `base rule still owes ${step}`);
  // A later working-tree edit is outside both selected commits.
  writeFileSync(policy, "throw new Error('dirty policy must not run');\n");
  assert.deepEqual(selectRange(repo, `${base}..${tip}`, installation).checks, selected.checks);
  assert.equal(git("rev-parse", "HEAD"), tip);
  const worktrees = git("worktree", "list", "--porcelain");
  assert.equal(worktrees.split("\n").filter(l => l.startsWith(`worktree ${directory}/`)).length, 1, "only the fixture's own primary tree remains registered");
  const committed = git("show", `${tip}:tooling/gate/owed.mjs`);
  assert.ok(committed.includes("export function selfTest(options) {"));
  writeFileSync(policy, committed.replace("export function selfTest(options) {", 'export function selfTest(options) { return "broken rule control"; }\nfunction unusedOriginalSelfTest(options) {'));
  git("add", "tooling/gate/owed.mjs");
  git("commit", "-qm", "break the rule self-check");
  assert.throws(() => selectRange(repo, `${tip}..HEAD`, installation), /broken rule control/);
});

test("a failed range worktree creation is identified as infrastructure",t=>{
 const repo=mkdtempSync(join(tmpdir(),"range-machine-"));t.after(()=>rmSync(repo,{recursive:true,force:true}));
 const env={...fixtureEnvironment(t),GIT_AUTHOR_NAME:"t",GIT_AUTHOR_EMAIL:"t@t",GIT_COMMITTER_NAME:"t",GIT_COMMITTER_EMAIL:"t@t"};
 const git=(...args:string[])=>execFileSync("git",gitArguments(args),{cwd:repo,env,encoding:"utf8",stdio:["ignore","pipe","pipe"]}).trim();
 git("init","-qb","main");writeFileSync(join(repo,"base"),"base");git("add","base");git("commit","-qm","base");const base=git("rev-parse","HEAD");
 writeFileSync(join(repo,"next"),"next");git("add","next");git("commit","-qm","next");
 const actual=execFileSync("sh",["-c","command -v git"],{env:fixtureEnvironment(t),encoding:"utf8"}).trim(),bin=join(repo,"bin"),attempt=join(repo,"attempt");mkdirSync(bin);
 const quote=(s:string)=>"'"+s.replaceAll("'","'\\''")+"'";
 writeFileSync(join(bin,"git"),`#!/bin/sh\nfirst=$1; second=$2\nif [ "$1" = --no-optional-locks ]; then first=$2; second=$3; fi\nif [ "$first" = worktree ] && [ "$second" = add ]; then pwd > ${quote(attempt)}; echo 'resource unavailable' >&2; exit 75; fi\nexec ${quote(actual)} "$@"\n`);chmodSync(join(bin,"git"),0o755);
 const prior=process.env.PATH;t.after(()=>{process.env.PATH=prior;});process.env.PATH=`${bin}:${prior}`;
 assert.throws(()=>selectRange(repo,`${base}..HEAD`),error=>selectionInfrastructure(error)&&String(error).includes("resource unavailable"));
 const registry=readFileSync(attempt,"utf8").trim();assert.equal(basename(registry),"registry.git");
 assert.equal(existsSync(dirname(registry)),false,"failed creation removes its private range directory");
 assert.equal(git("for-each-ref","--format=%(refname)","refs/nts-selector/"),"","failed creation removes its pins");
});

test("Cargo infrastructure crosses the endpoint process without becoming a policy refusal", t => {
  const repo = mkdtempSync(join(tmpdir(), "range-cargo-"));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const env = { ...fixtureEnvironment(t), GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" };
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: repo, env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
  const gate = join(repo, "tooling/gate");
  mkdirSync(gate, { recursive: true });
  mkdirSync(join(repo, "tooling/inputs"));
  copyModuleClosure(["tooling/gate/owed-range.ts"],repo);
  writeFileSync(join(repo, "Cargo.toml"), "[workspace]\n");
  writeFileSync(join(gate, "owed.mjs"), `
import {readFileSync} from "node:fs";
import {SelectionInfrastructureError} from "./owed-range.ts";
const mode=readFileSync(new URL("../../mode",import.meta.url),"utf8");
export function crates(){
 if(mode==="typed")throw new SelectionInfrastructureError("cargo metadata --no-deps --offline: metadata control stderr");
 return mode==="legacy"?null:new Map();
}
export const selfTest=()=>mode==="legacy"||mode==="policy"?"broken policy control":null;
export const owed=()=>[{name:"control",paths:[],steps:["tooling"],arms:[]}];
export const gateSteps=rules=>rules.flatMap(r=>r.steps);
export const allSteps=()=>["tooling"];
`);
  writeFileSync(join(repo, "mode"), "healthy");
  git("init", "-qb", "main"); git("add", "."); git("commit", "-qm", "healthy metadata");
  const base = git("rev-parse", "HEAD");
  for (const mode of ["typed", "legacy", "policy", "healthy"]) {
    writeFileSync(join(repo, "mode"), mode);
    git("add", "mode"); git("commit", "-qm", mode);
    if (mode === "healthy") {
      assert.deepEqual(selectRange(repo, `${base}..HEAD`).checks.steps, ["tooling"]);
    } else {
      assert.throws(() => selectRange(repo, `${base}..HEAD`), error => {
        assert.equal(selectionInfrastructure(error), mode !== "policy", String(error));
        assert.match(String(error), mode === "typed" ? /metadata control stderr/ : mode === "legacy" ? /Cargo metadata is unavailable/ : /broken policy control/);
        return true;
      });
    }
  }
});

function newPathFixture(t) {
  const repo=mkdtempSync(join(tmpdir(),"owed-new-path-"));t.after(()=>rmSync(repo,{recursive:true,force:true}));
  const env={...fixtureEnvironment(t),GIT_AUTHOR_NAME:"t",GIT_AUTHOR_EMAIL:"t@t",GIT_COMMITTER_NAME:"t",GIT_COMMITTER_EMAIL:"t@t"};
  const git=(...args:string[])=>execFileSync("git",gitArguments(args),{cwd:repo,env,encoding:"utf8",stdio:["ignore","pipe","pipe"]}).trim();
  const write=(path:string,text:string)=>{mkdirSync(join(repo,path,".."),{recursive:true});writeFileSync(join(repo,path),text);};
  write("tooling/gate/all.sh","node tooling/conformance/named-new.ts\n");
  write("tooling/gate/rules.json","{\"version\":1}\n");
  write("tooling/gate/policy.ts","export const leafStep='tooling';\n");
  const policy=`import {existsSync,readFileSync} from 'node:fs';
import {leafStep} from './policy.ts';
export const SELECTOR_POLICY_DATA=['tooling/gate/all.sh','tooling/gate/rules.json'];
export const allSteps=()=>['build','tests','tooling','profile','full'];
export const selfTest=()=>null;
export function owed(changes){
 JSON.parse(readFileSync('tooling/gate/rules.json','utf8'));
 const script=readFileSync('tooling/gate/all.sh','utf8');
 return [{name:'always',paths:[],steps:['tests'],arms:[]},...changes.map(c=>({name:c.path,paths:[c.path],steps:existsSync(c.path)?[script.includes(c.path)?'profile':leafStep]:[],full:!existsSync(c.path),arms:[]}))];
}
export const gateSteps=rules=>rules.some(row=>row.full)?allSteps():[...new Set(rules.flatMap(row=>row.steps))];
`;
  write("tooling/gate/owed.mjs",policy);git("init","-qb","main");git("add",".");git("commit","-qm","stable selector");
  return {repo,git,write,policy,base:git("rev-parse","HEAD"),commit:()=>{git("add",".");git("commit","-qm","candidate");return selectRange(repo,`${git('rev-parse','HEAD^')}..HEAD`);}};
}

test("a new census leaf uses candidate reach when the complete selector identity is unchanged",t=>{
  const f=newPathFixture(t);f.write("tooling/census/new.test.ts","export const control=1;\n");
  const selected=f.commit();assert.deepEqual(selected.checks.steps,['tests','tooling']);
  assert.deepEqual(selected.views[0].rules.map(row=>row.name),['always']);
});
test("a new leaf plus a selector edit retains the base fallback",t=>{
  const f=newPathFixture(t);f.write("tooling/census/new.test.ts","export const control=1;\n");
  f.write("tooling/gate/owed.mjs",f.policy+'\n// one-line policy edit\n');
  assert.ok(f.commit().checks.steps.includes('full'));
});
test("a new file named by a gate script keeps its actual reader step",t=>{
  const f=newPathFixture(t);f.write("tooling/conformance/named-new.ts","export const control=1;\n");
  assert.deepEqual(f.commit().checks.steps,['tests','profile']);
});
test("transitive imports and rule data both prevent stable-selector narrowing when changed",t=>{
  for(const path of ['tooling/gate/policy.ts','tooling/gate/rules.json']){
    const f=newPathFixture(t);f.write("tooling/census/new.test.ts","export const control=1;\n");
    f.write(path,path.endsWith('.ts')?"export const leafStep='tooling'; // changed helper\n":"{\"version\":2}\n");
    assert.ok(f.commit().checks.steps.includes('full'),path);
  }
});

test('the CLI self-test is stable beside ignored outputs and consults no Rust selector record',t=>{
  const directory=mkdtempSync(join(tmpdir(),'owed-committed-self-test-')),repo=join(directory,'repo');
  t.after(()=>rmSync(directory,{recursive:true,force:true}));
  const env={...fixtureEnvironment(t),GIT_AUTHOR_NAME:'t',GIT_AUTHOR_EMAIL:'t@t',GIT_COMMITTER_NAME:'t',GIT_COMMITTER_EMAIL:'t@t'};
  const ignored='ignored-control.tsbuildinfo',f=fixtureRepository(t,repo,env,{ignoredRuntimeInput:ignored});
  const run=()=>execFileSync(process.execPath,['tooling/gate/owed.mjs','--self-test'],{cwd:repo,env:f.env,encoding:'utf8',stdio:['ignore','pipe','pipe']});
  const clean=run();assert.match(clean,/self-test: each change selects its arms/);
  assert.doesNotMatch(clean,/Rust selector/,'no record decision is consulted');
  writeFileSync(join(repo,ignored),'retained ignored build output\n');
  assert.equal(run(),clean,'ignored caller outputs do not change canonical answers');
  writeFileSync(join(repo,'docs/runtime-input.txt'),'real committed runtime input edit\n');
  const git=(args:string[])=>execFileSync('git',gitArguments(args),{cwd:repo,env,encoding:'utf8',stdio:['ignore','pipe','pipe']});
  git(['add','--','docs/runtime-input.txt']);git(['commit','-qm','candidate runtime input changes']);
  assert.equal(run(),clean,'a committed runtime input edit leaves the self-test unchanged');
});

test("the real unchanged selector reaches a newly added census test without a core fallback",async t=>{
  const directory=mkdtempSync(join(tmpdir(),"owed-real-leaf-"));
  const repo=join(directory,basename(directory)+"-repo"),env={...fixtureEnvironment(t),GIT_AUTHOR_NAME:"t",GIT_AUTHOR_EMAIL:"t@t",GIT_COMMITTER_NAME:"t",GIT_COMMITTER_EMAIL:"t@t"};
  t.after(()=>rmSync(directory,{recursive:true,force:true}));
  const git=(...args:string[])=>execFileSync("git",gitArguments(["-c","core.hooksPath=/dev/null",...args]),{cwd:repo,env,encoding:"utf8",stdio:["ignore","pipe","pipe"]}).trim();
  const {env:installation}=fixtureRepository(t,repo,env);
  const base=git("rev-parse","HEAD"),path="tooling/census/new-scope-control.test.ts";
  writeFileSync(join(repo,path),"import {test} from 'node:test';test('new leaf',()=>{});\n");git("add",path);git("commit","-qm","new leaf");
  const selected=selectRange(repo, `${base}..HEAD`, installation);
  assert.equal(selected.rustRecords,undefined,'no Rust selector record is consulted');
  assert.deepEqual(selected.candidateNewPaths?.paths,[path]);
  assert.ok(selected.checks.steps.includes("tooling"));
  assert.equal(selected.views.some(view=>view.rules.some(rule=>rule.name==="owes the full gate")),false);
  assert.deepEqual([...selected.checks.steps].sort(),["old-paths","test-host","test-timing","tooling","tooling-types"],"a tooling leaf owes no Rust step, and a new test owes the timing lint");
  assert.ok(selected.checks.tooling?.split("\n").includes(path),"the new test owes itself");
  assert.ok(selected.checks.tooling!.split("\n").length<20,"and the few files whose type project reads it, never the whole suite");
});

const LIFETIME_BOUND_MS=120_000;
/** A selector source lifetime in its own process, under a private HOME, so
 * its range folder is observed in isolation from the account's cache. */
function sourceLifetime(t:Parameters<typeof fixtureEnvironment>[0]){
  const directory=mkdtempSync(join(tmpdir(),"owed-lifetime-")),repo=join(directory,"repo"),home=join(directory,"home");
  const parent=join(home,".cache/nts-owed-range");
  const base=fixtureEnvironment(t,{HOME:home,GIT_AUTHOR_NAME:"t",GIT_AUTHOR_EMAIL:"t@t",GIT_COMMITTER_NAME:"t",GIT_COMMITTER_EMAIL:"t@t"});
  const children:{child:ReturnType<typeof spawn>;group:ReturnType<typeof ownedProcessGroup>}[]=[];
  t.after(async()=>{
    for(const {child,group} of children)if(child.exitCode===null&&child.signalCode===null)group?.signal("SIGKILL");
    await Promise.all(children.map(({child})=>child.exitCode!==null||child.signalCode!==null?Promise.resolve():new Promise<void>(done=>child.once("close",()=>done()))));
    rmSync(directory,{recursive:true,force:true});
  });
  mkdirSync(repo,{recursive:true});mkdirSync(home,{recursive:true});
  const git=(...args:string[])=>execFileSync("git",gitArguments(args),{cwd:repo,env:base,encoding:"utf8",stdio:["ignore","pipe","pipe"]}).trim();
  git("init","-qb","main");
  writeFileSync(join(repo,"base"),"base\n");
  // This lifetime observes receipt registration before a linker can publish.
  writeFileSync(join(repo,"pnpm-lock.yaml"),"supplied linker control\n");
  mkdirSync(join(repo,"tooling/inputs"),{recursive:true});
  writeFileSync(join(repo,"tooling/inputs/link.sh"),"#!/bin/sh\nexit 0\n");
  git("add",".");git("commit","-qm","base");
  const env=oracleWorkspaceEnvironment(t,privateDependencyCache(t,repo),base);
  assignTestValues(env,{HOME:home});
  const script=`import {withSelectorSources} from ${JSON.stringify(new URL("./owed-range.ts",import.meta.url).href)};
import {execFileSync,spawnSync} from 'node:child_process';import {readdirSync} from 'node:fs';
const [repo,mode,parent]=process.argv.slice(1);
const head=execFileSync('git',['--no-optional-locks','rev-parse','HEAD'],{cwd:repo,encoding:'utf8'}).trim();
try{withSelectorSources(repo,[head],sources=>{
  const tree=sources.prepare(0);
  if(mode==='list'){process.stdout.write(JSON.stringify({tree,listed:readdirSync(parent).sort()})+'\\n');return;}
  if(mode==='throw'){process.stdout.write(JSON.stringify({tree})+'\\n');throw Error('supplied operation failure');}
  // The held child announces the tree itself, so the test signals only once a
  // process of this group blocks the operation. It holds until the test ends
  // this process's stdin pipe, or signals the group.
  const held=spawnSync('sh',['-c','echo "$1"; exec cat','sh',JSON.stringify({tree})],{stdio:['inherit','inherit','ignore']});
  if(held.status!==0)throw Error('held operation ended by '+(held.signal??held.status));
});}catch(error){console.error(String(error));process.exitCode=1;}`;
  /** Starts the lifetime as its own process group; holding() resolves once a process of that group blocks its operation. */
  const start=(mode:string)=>{
    const child=spawn(process.execPath,["--input-type=module","-e",script,repo,mode,parent],{env,detached:true,stdio:["pipe","pipe","pipe"]}),group=ownedProcessGroup(child);children.push({child,group});
    let out="",err="";child.stdout!.on("data",bytes=>out+=bytes);child.stderr!.on("data",bytes=>err+=bytes);
    const closed=new Promise<{code:number|null;signal:NodeJS.Signals|null;out:string;err:string}>(done=>child.once("close",(code,signal)=>done({code,signal,out,err})));
    const ended=()=>child.exitCode!==null||child.signalCode!==null;
    // Named bounds inside the runner's silence guard: a fixture that never
    // holds or never ends fails here, by its name.
    const holding=()=>waitFor(`the ${mode} lifetime to hold its tree`,()=>out.includes("\n")||ended(),{timeoutMs:LIFETIME_BOUND_MS});
    const end=async()=>{await waitFor(`the ${mode} lifetime to end`,ended,{timeoutMs:LIFETIME_BOUND_MS});return closed;};
    return {child,group,closed:end,holding,tree:()=>JSON.parse(out.split("\n")[0]!).tree as string};
  };
  const listing=()=>existsSync(parent)?readdirSync(parent).sort():[];
  return {repo,home,parent,env,git,start,listing};
}

test("a thrown operation error removes the run's range folder, tree and pins",async t=>{
  const f=sourceLifetime(t),run=f.start("throw");
  const result=await run.closed();
  assert.equal(result.code,1,result.err);assert.match(result.err,/supplied operation failure/);
  assert.equal(existsSync(run.tree()),false,"the endpoint tree is removed");
  assert.deepEqual(f.listing(),[],"no range folder remains");
  assert.equal(f.git("for-each-ref","--format=%(refname)","refs/nts-selector/"),"","no source pin remains");
});

test("a SIGTERM to a lifetime blocked in its operation removes its range folder and ends nonzero",async t=>{
  const f=sourceLifetime(t),run=f.start("hold");
  await run.holding();
  assert.ok(existsSync(run.tree()),"the lifetime holds its tree while blocked");
  run.group!.signal("SIGTERM");
  const result=await run.closed();
  // The held signal survives cleanup as a nonzero status: 143, or the killed
  // operation's own failure. #928 makes the command owner keep 143 itself.
  assert.equal(result.signal,null,"the signal waits for cleanup instead of ending the process");
  assert.notEqual(result.code,0,result.err);
  assert.deepEqual(f.listing(),[],"no range folder remains after SIGTERM");
  assert.equal(f.git("for-each-ref","--format=%(refname)","refs/nts-selector/"),"","no source pin remains");
});

test("the next selector collects a SIGKILLed owner's folder and receipts, and never a live or legacy folder",async t=>{
  const f=sourceLifetime(t),run=f.start("hold");
  await run.holding();
  run.group!.signal("SIGKILL");
  const killed=await run.closed();assert.equal(killed.signal,"SIGKILL");
  const [left,...others]=f.listing();
  assert.equal(others.length,0);assert.match(left!,new RegExp(`^range-${run.child.pid}-[0-9]+-[a-f0-9]{32}-[A-Za-z0-9]{6}$`),"named by its owner from birth");
  const record=JSON.parse(readFileSync(join(f.parent,left!,"owner.json"),"utf8"));
  assert.equal(record.version,3);assert.equal(record.receipts.length,2,"the prepared tree's receipts are recorded before they exist");
  // Identities come from the real owner names: this boot, the dead PID with
  // a start no live process has, and a live lifetime held while collection runs.
  const [,deadPid,,boot]=/^range-([0-9]+)-([0-9]+)-([a-f0-9]{32})-/.exec(left!)!;
  const holder=f.start("hold");await holder.holding();
  const live=basename(dirname(holder.tree())),legacy="range-abcDEF",claimed=`collect-${deadPid}-0-${boot}-dead01`;
  assert.match(live,/^range-[0-9]+-[0-9]+-[a-f0-9]{32}-[A-Za-z0-9]{6}$/);
  for(const name of [legacy,claimed])mkdirSync(join(f.parent,name));
  // A collector that died after claiming: its claim is collected with the receipts it lists.
  const receipt=join(f.home,".cache/nts-dependencies","a".repeat(64),"trees","b".repeat(64)+".json");
  mkdirSync(dirname(receipt),{recursive:true});writeFileSync(receipt,"{}\n");
  writeFileSync(join(f.parent,claimed,"owner.json"),JSON.stringify({version:3,receipts:[receipt]})+"\n");
  // A dead owner whose record a power cut left torn: its death alone proves the folder abandoned.
  const torn=`range-${deadPid}-0-${boot}-torn01`;mkdirSync(join(f.parent,torn));writeFileSync(join(f.parent,torn,"owner.json"),'{"version":3,"rec');
  const next=f.start("list"),result=await next.closed();
  assert.equal(result.code,0,result.err);
  const listed:string[]=JSON.parse(result.out.split("\n")[0]!).listed;
  assert.deepEqual(listed.filter(name=>name!==basename(dirname(next.tree()))),[legacy,live].sort(),"only dead owners' folders are collected");
  assert.equal(existsSync(receipt),false,"a collected claim's receipts are removed");
  assert.deepEqual(f.listing(),[legacy,live].sort(),"the collector's own folder is removed too");
  assert.equal(f.git("for-each-ref","--format=%(refname)","refs/nts-selector/").split("\n").length,1,"the dead owner's pin is collected; the live holder's remains");
  holder.child.stdin!.end();
  const ended=await holder.closed();assert.equal(ended.code,0,ended.err);
  assert.deepEqual(f.listing(),[legacy],"the live holder removes its own folder when it ends");
  assert.equal(f.git("for-each-ref","--format=%(refname)","refs/nts-selector/"),"","no source pin remains");
});

test("each commit's own reach comes from one rules load per endpoint, and agrees with its own range", t => {
  const repo=mkdtempSync(join(tmpdir(),"owed-each-"));
  t.after(()=>rmSync(repo,{recursive:true,force:true}));
  const loads=join(repo,"..",`${basename(repo)}.loads`);
  t.after(()=>rmSync(loads,{force:true}));
  mkdirSync(join(repo,"tooling/gate"),{recursive:true});
  const env={...fixtureEnvironment(t),GIT_AUTHOR_NAME:"test",GIT_AUTHOR_EMAIL:"test@example.invalid",GIT_COMMITTER_NAME:"test",GIT_COMMITTER_EMAIL:"test@example.invalid"};
  const git=(...args:string[])=>execFileSync("git",gitArguments(args),{cwd:repo,env,encoding:"utf8",stdio:["ignore","pipe","pipe"]}).trim();
  // Each load of the rules counts itself, as a graph build would cost.
  const code=`import {appendFileSync} from "node:fs";if(!process.argv.includes("--self-test"))appendFileSync(${JSON.stringify(loads)},"load\\n");
export const owed=changes=>{const src=changes.filter(c=>c.path.startsWith("src/"));return src.length?[{name:"src",paths:src.map(c=>c.path),steps:["tests"],arms:[]}]:[];};
export const gateSteps=rules=>rules.flatMap(r=>r.steps);
export const allSteps=()=>["tests","tooling"];
if(process.argv.includes("--self-test"))console.log("legacy self-test passed");\n`;
  writeFileSync(join(repo,"tooling/gate/owed.mjs"),code);git("init","-qb","main");git("add",".");git("commit","-qm","base");
  const base=git("rev-parse","HEAD"),commits:string[]=[];
  for(const [path,subject] of [["src/a.ts","reaches tests"],["docs/x.md","reaches nothing"],["src/b.ts","reaches tests again"]] as const){
    mkdirSync(join(repo,dirname(path)),{recursive:true});writeFileSync(join(repo,path),subject+"\n");
    git("add",".");git("commit","-qm",subject);commits.push(git("rev-parse","HEAD"));
  }
  const each=selectEach(repo,base,commits.at(-1)!,commits);
  assert.equal(readFileSync(loads,"utf8").split("\n").filter(Boolean).length,2,"the rules are loaded once at each end");
  const checks=(commit:string)=>{const got=each.get(commit)!;assert.ok(!("unknown" in got),JSON.stringify(got));return got.checks;};
  assert.deepEqual(commits.map(commit=>checks(commit).steps),[["tests"],[],["tests"]]);
  for(const commit of commits)assert.deepEqual(checks(commit),selectRange(repo,`${commit}^..${commit}`).checks,"the same as its own range");
});

test("a commit the rules cannot answer for is unknown, and the others are still answered", t => {
  const repo=mkdtempSync(join(tmpdir(),"owed-each-unknown-"));
  t.after(()=>rmSync(repo,{recursive:true,force:true}));
  mkdirSync(join(repo,"tooling/gate"),{recursive:true});
  const env={...fixtureEnvironment(t),GIT_AUTHOR_NAME:"test",GIT_AUTHOR_EMAIL:"test@example.invalid",GIT_COMMITTER_NAME:"test",GIT_COMMITTER_EMAIL:"test@example.invalid"};
  const git=(...args:string[])=>execFileSync("git",gitArguments(args),{cwd:repo,env,encoding:"utf8",stdio:["ignore","pipe","pipe"]}).trim();
  const code=`export const owed=changes=>{if(changes.some(c=>c.path==="poison"))throw new Error("cannot judge poison here");return changes.length?[{name:"any",paths:changes.map(c=>c.path),steps:["tests"],arms:[]}]:[];};
export const gateSteps=rules=>rules.flatMap(r=>r.steps);
export const allSteps=()=>["tests","tooling"];
if(process.argv.includes("--self-test"))console.log("legacy self-test passed");\n`;
  writeFileSync(join(repo,"tooling/gate/owed.mjs"),code);git("init","-qb","main");git("add",".");git("commit","-qm","base");
  const base=git("rev-parse","HEAD"),commits:string[]=[];
  for(const path of ["poison","fine"]){writeFileSync(join(repo,path),path+"\n");git("add",".");git("commit","-qm",path);commits.push(git("rev-parse","HEAD"));}
  const each=selectEach(repo,base,commits.at(-1)!,commits);
  assert.match(JSON.stringify(each.get(commits[0]!)),/"unknown":"Error: cannot judge poison here"/);
  const fine=each.get(commits[1]!)!;
  assert.ok(!("unknown" in fine)&&JSON.stringify(fine.checks.steps)==='["tests"]',JSON.stringify(fine));
});

/** A repository whose committed rules are `policy(body)`; `commit` adds files and returns HEAD. */
function policyRepository(t: import("node:test").TestContext, name: string) {
  const repo = mkdtempSync(join(tmpdir(), name));
  t.after(() => rmSync(repo, { recursive: true, force: true }));
  const env = { ...fixtureEnvironment(t), GIT_AUTHOR_NAME: "t", GIT_AUTHOR_EMAIL: "t@t", GIT_COMMITTER_NAME: "t", GIT_COMMITTER_EMAIL: "t@t" };
  const git = (...args: string[]) => execFileSync("git", gitArguments(args), { cwd: repo, env, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
  const commit = (files: Record<string, string>) => {
    for (const [path, body] of Object.entries(files)) { mkdirSync(dirname(join(repo, path)), { recursive: true }); writeFileSync(join(repo, path), body); }
    git("add", "."); git("commit", "-qm", "change"); return git("rev-parse", "HEAD");
  };
  git("init", "-qb", "main");
  return { repo, commit };
}

test("a long range bounds each serialized request and loads each endpoint once", t => {
  const { repo, commit } = policyRepository(t, "owed-each-long-");
  const loads = join(repo, "loads");
  const source = "src/item.ts", docs = "docs/item.md";
  const rules = `
import {appendFileSync} from "node:fs";
appendFileSync(${JSON.stringify(loads)}, "load\\n");
export const selfTest = () => null;
export const owed = changes => changes.filter(change => change.path === ${JSON.stringify(source)}
  && change.before?.startsWith("body") && change.after?.startsWith("body"))
  .map(change => ({name:"src",paths:[change.path],steps:["tests"],arms:[]}));
export const gateSteps = rules => rules.flatMap(rule => rule.steps);
export const allSteps = () => ["tests"];
`;
  const base = commit({ "tooling/gate/owed.mjs": rules, [source]: "body", [docs]: "body" });
  const expected: string[][] = [];
  const commits = Array.from({ length: 636 }, (_, index) => {
    const isSource = index % 2 === 0;
    expected.push(isSource ? ["tests"] : []);
    return commit({ [isSource ? source : docs]: "body" + "x".repeat(1024) + index });
  });
  const limit = 16 * 1024;
  const lengths: number[] = [];
  const each = selectEach(repo, base, commits.at(-1)!, commits, undefined, request => {
    const text = JSON.stringify(request);
    if (text.length > limit) throw new RangeError(`selector request has ${text.length} code units, beyond the test limit of ${limit}`);
    lengths.push(text.length);
    return text;
  });
  assert.equal(lengths.length, commits.length + 3, "one request per commit, two endpoint envelopes and the fan-out envelope");
  assert.ok(lengths.slice(0, commits.length).reduce((sum, length) => sum + length, 0) > limit);
  assert.deepEqual([...each.keys()], commits);
  assert.deepEqual([...each.values()].map(answer => {
    assert.ok(!("unknown" in answer), JSON.stringify(answer));
    return answer.checks.steps;
  }), expected);
  assert.equal(readFileSync(loads, "utf8"), "load\nload\n");
});

for (const fault of ["endpoint failure", "missing answer", "invalid answer"] as const) {
  test(`a batch with ${fault} grants no reach and removes its staged files`, t => {
    const { repo, commit } = policyRepository(t, "owed-each-incomplete-");
    const receipt = join(repo, "source-directory");
    const policy = `
export const selfTest = () => null;
export const allSteps = () => ["tests"];
export const gateSteps = rules => rules.flatMap(rule => rule.steps);
`;
    const rule = `[{name:"control",paths:[],steps:["tests"],arms:[]}]`;
    const base = commit({ "tooling/gate/owed.mjs": policy + `export const owed = () => ${rule};` });
    const first = commit({ fine: "" });
    const second = commit({ poison: "" });
    const tip = commit({ "tooling/gate/owed.mjs": policy + `
import {readFileSync,rmSync,writeFileSync} from "node:fs";
import {dirname,join} from "node:path";
export function owed(changes) {
  if (changes.some(change => change.path === "poison")) {
    const directory = dirname(process.cwd());
    const previous = join(directory,"batch","answers-1","0.json");
    if (!readFileSync(previous,"utf8")) throw new Error("first answer was not staged");
    writeFileSync(${JSON.stringify(receipt)},directory);
    ${fault === "endpoint failure"
      ? `throw Object.assign(new Error("supplied endpoint failure"), {code:"NTS_SELECTION_INFRASTRUCTURE"});`
      : fault === "missing answer" ? `rmSync(previous);` : `writeFileSync(previous,'{"unknown":17}');`}
  }
  return ${rule};
}
` });
    assert.throws(() => selectEach(repo, base, tip, [first, second, tip]), error => {
      assert.equal(selectionInfrastructure(error), true);
      if (fault === "endpoint failure") assert.match(String(error), /supplied endpoint failure/);
      else {
        assert.ok(String(error).includes(`selector batch answer for ${first} at ${tip}`));
        assert.match(String(error), fault === "missing answer" ? /ENOENT/ : /invalid unknown owed selection/);
      }
      return true;
    });
    assert.equal(existsSync(readFileSync(receipt, "utf8")), false);
  });
}

const REGION = JSON.stringify(new URL("./corpus-region.ts", import.meta.url).href);
/** Rules that know the corpus region: each rule names the mode its graph was asked to read. */
const corpusRules = (owed = "[{name:'read '+(trust?.corpusProjects??'program'),paths:trust?.corpusChanges??[],steps:['tooling'],arms:[]}]") => `
import {corpusProjectsFor,CorpusRegionEscape} from ${REGION};
export const allSteps=()=>["tooling"];
export const selfTest=()=>null;
export const corpusMode=changes=>corpusProjectsFor(changes.map(change=>change.path),new Set());
export const owed=(changes,trust)=>${owed};
export const gateSteps=rules=>[...new Set(rules.flatMap(rule=>rule.steps))];
`;

test("both endpoints read the corpus projects in the one mode the range's changes decide, and an older endpoint reads as it always did", t => {
  const { repo, commit } = policyRepository(t, "owed-corpus-mode-");
  const base = commit({ "tooling/gate/owed.mjs": corpusRules(), "tooling/x.ts": "", "tests/p/main.ts": "" });
  const modes = (range: string) => selectRange(repo, range).views.map(view => [view.corpusProjects, view.rules[0]!.name]);
  const leaf = commit({ "tooling/x.ts": "// edit" });
  assert.deepEqual(modes(`${base}..${leaf}`), [["declared", "read declared"], ["declared", "read declared"]]);
  // A declared question carries its changed paths, whose own corpus declarations are read checked.
  assert.deepEqual(selectRange(repo, `${base}..${leaf}`).views.map(view => view.rules[0]!.paths), [["tooling/x.ts"], ["tooling/x.ts"]]);
  const corpus = commit({ "tests/p/main.ts": "// edit" });
  assert.deepEqual(modes(`${leaf}..${corpus}`), [["checked", "read checked"], ["checked", "read checked"]]);
  assert.deepEqual(selectRange(repo, `${leaf}..${corpus}`).views.map(view => view.rules[0]!.paths), [[], []], "a checked graph needs no changed paths");
  // A range with any region path is checked at both ends, however many leaf paths beside it.
  const both = commit({ "tooling/x.ts": "// again", "tests/p/main.ts": "// again" });
  assert.deepEqual(modes(`${leaf}..${both}`), [["checked", "read checked"], ["checked", "read checked"]]);
  // Rules from before the region: no mode, and every Program, as before.
  const { repo: old, commit: oldCommit } = policyRepository(t, "owed-corpus-legacy-");
  const legacy = oldCommit({ "tooling/gate/owed.mjs": corpusRules().replace(/^export const corpusMode=.*$/m, ""), "tooling/x.ts": "" });
  const upgraded = oldCommit({ "tooling/gate/owed.mjs": corpusRules(), "tooling/x.ts": "// edit" });
  assert.deepEqual(selectRange(old, `${legacy}..${upgraded}`).views.map(view => [view.corpusProjects, view.rules[0]!.name]),
    [[undefined, "read declared"], ["declared", "read declared"]], "the older endpoint is given the mode and ignores it");
});

test("views read in different corpus modes are never compared", () => {
  const at = (corpusProjects: "declared" | "checked") => ({ ...view(["build"], null, null), corpusProjects });
  assert.throws(() => unionViews([at("declared"), at("checked")]), /range endpoints read the corpus projects differently: declared at 0+, checked at 0+/);
  assert.deepEqual(unionViews([at("checked"), at("checked")]).steps, ["build"]);
  assert.deepEqual(unionViews([view(["build"], null, null), at("declared")]).steps, ["build"], "an older endpoint has no mode to compare");
});

test("a corpus project reading outside the region refuses the change by name, while an unavailable instrument still holds it", t => {
  const { repo, commit } = policyRepository(t, "owed-corpus-escape-");
  const escape = "(()=>{throw new CorpusRegionEscape('tests/p/tsconfig.json','tooling/x.ts','includes');})()";
  const base = commit({ "tooling/gate/owed.mjs": corpusRules(escape), "tooling/x.ts": "" });
  const tip = commit({ "tooling/x.ts": "// edit" });
  assert.throws(() => selectRange(repo, `${base}..${tip}`), error => {
    assert.equal(selectionInfrastructure(error), false, "a refusal of the change, never a hold");
    assert.match(String(error), /cannot evaluate owed rules at [a-f0-9]{40}: selector endpoint [a-f0-9]{40} exited 1: CorpusRegionEscape: corpus project tests\/p\/tsconfig.json includes tooling\/x.ts, outside the corpus region/);
    return true;
  });
  // Control: the same endpoint failing as an instrument is infrastructure.
  const unavailable = "(()=>{throw Object.assign(new Error('selector input unavailable'),{code:'NTS_SELECTION_INFRASTRUCTURE'});})()";
  const held = commit({ "tooling/gate/owed.mjs": corpusRules(unavailable) });
  const after = commit({ "tooling/x.ts": "// later" });
  assert.throws(() => selectRange(repo, `${held}..${after}`), error => selectionInfrastructure(error) && /selector worker unavailable at [a-f0-9]{40}: .*selector input unavailable/.test(String(error)));
});

test("an endpoint asked to answer a change in the region from a declared graph refuses", t => {
  const { repo, commit } = policyRepository(t, "owed-corpus-guard-");
  const head = commit({ "tooling/gate/owed.mjs": corpusRules(), "tests/p/main.ts": "" });
  const ask = (corpusProjects: string, path: string) => spawnSync(process.execPath, [new URL("./owed-range.ts", import.meta.url).pathname, "--endpoint", repo, head], {
    cwd: repo, encoding: "utf8", env: fixtureEnvironment(t),
    input: JSON.stringify({ version: 1, changes: [{ path, added: false, deleted: false }], acceptedRustRecordBlob: null, corpusProjects }) });
  const refused = ask("declared", "tests/p/main.ts");
  assert.equal(refused.status, 1, refused.stderr);
  assert.match(refused.stderr, /a declared corpus graph was asked a change in the corpus region/);
  const control = ask("declared", "tooling/x.ts");
  assert.equal(control.status, 0, control.stderr);
  assert.equal(JSON.parse(control.stdout).corpusProjects, "declared");
  assert.equal(ask("sideways", "tooling/x.ts").status, 1, "an unknown mode is refused");
});
