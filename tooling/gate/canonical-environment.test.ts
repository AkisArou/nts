import assert from 'node:assert/strict';
import {beforeEach,test} from 'node:test';
import {dirname,join} from 'node:path';
import {FIXTURE_ENVIRONMENT} from './cache-environment.ts';
import {FIXTURE_DEPENDENCY_CACHE} from './cache-capabilities.ts';
import {runTemporaryIdentity} from './run-temporary.ts';
import {ENVIRONMENT_CONTEXT,assertSealedOracleRun} from '../differential/oracle-seal/main.ts';
import {assertNoObservedProcessUsers} from '../landing/tree-users.ts';
import * as hostEnvironmentAuthority from './host-environment.ts';
import {FIXED_AMBIENT,measuredCompileEnvironment,nodeCompileCacheRoot} from './host-environment.ts';
import {assertLandingEnvironment,ENVIRONMENT_EXPERIMENT,oracleEntryInputs,runParentHandoff,oracleStepEnvironment,reportEnvironment,runPinnedEnvironment,sealOracleRun} from './canonical-environment.ts';
import {ACCEPTED_BASE} from './accepted-revision-data.ts';
import {CaseBudgetError,ToolingInstrumentError,completedStep,failedParentCapture,instrumentPolicy,nodeHeapOomReason,readStepInstrument} from './step-result.ts';
import {environmentFixture,home,oracle,source} from './canonical-environment-fixture.ts';
import {JOB_ENV} from './live-admission.ts';
import {RANK_SLICES} from './ranks.ts';
import {newToolingSlice} from './tooling-slice.ts';
import {rejectLiveTestEffects} from './reject-live-test-effects.ts';

beforeEach(t=>rejectLiveTestEffects(t));

test('only the run owner can hand an accepted base to a step',()=>{
  const {run,base,plan}=environmentFixture(),sha='a'.repeat(40),foreign='b'.repeat(40);
  const launcher={...base,[ACCEPTED_BASE]:foreign};
  assert.equal(plan(launcher,{run,standalone:true}).env[ACCEPTED_BASE],undefined);
  const owner=plan(launcher,{run,standalone:true,owned:{[ACCEPTED_BASE]:sha}});
  assert.equal(owner.report.canonical,true);
  assert.equal(plan({...owner.env,[ACCEPTED_BASE]:foreign},{run}).env[ACCEPTED_BASE],sha);
});

test("owned Node cache storage retains its temporary and ignores a shell cache override",()=>{
  const {run,base,cache}=environmentFixture();
  assert.equal(nodeCompileCacheRoot({},()=>home),join(home,".cache/nts/node-compile-cache/v1"));
  assert.deepEqual(cache({...base,[FIXTURE_ENVIRONMENT]:undefined,TMPDIR:"/tmp",NODE_COMPILE_CACHE:"/tmp/shell-cache"},run),
    {TMPDIR:run,NODE_COMPILE_CACHE:nodeCompileCacheRoot({},()=>home)});
});

test("owned Node cache storage refuses invalid temporary candidates by name",()=>{
  const {run,base,cache,write,put}=environmentFixture(),file=join(run,"file"),link=join(run,"link");
  write(file,"not a directory");put(link,"link");
  for(const temporary of ["relative","/tmp",join(home,".cache"),join(run,"missing"),file,link])
    assert.throws(()=>cache(base,temporary),/owned Node cache temporary/);
});

test("owned Node cache storage refuses a selected home cache root",()=>{
  const {run,base,cache,mkdir}=environmentFixture(),selectedHome=join(run,"selected-home"),selectedCache=join(selectedHome,".cache");
  mkdir(selectedCache);
  assert.throws(()=>cache({...base,HOME:selectedHome},selectedCache),/owned Node cache temporary/);
});

test("owned Node cache storage preserves a validated canonical temporary",()=>{
  const {run,base,plan,cache}=environmentFixture(),planned=plan(base,{run});
  assert.equal(cache(planned.env,planned.env.TMPDIR!).TMPDIR,planned.env.TMPDIR);
  assert.throws(()=>cache({...planned.env,TMPDIR:"/tmp"},run),/owned Node cache temporary/);
});

test("canonical Node cache storage has one owned root across nested runs",()=>{
  const {run,base,plan}=environmentFixture(),expected=join(home,".cache/nts/node-compile-cache/v1");
  const parent=plan({...base,[FIXTURE_ENVIRONMENT]:undefined,NODE_COMPILE_CACHE:"/tmp/shell-cache"},{run});
  assert.equal(parent.env.NODE_COMPILE_CACHE,expected);
  assert.equal(parent.report.ambient.NODE_COMPILE_CACHE,expected);
  const child=plan({...parent.env,NODE_COMPILE_CACHE:"/tmp/child-cache"},{run:join(run,"child")});
  assert.equal(child.env.NODE_COMPILE_CACHE,expected);
  assert.equal(child.env.TMPDIR,join(run,"child/tmp"));
});

test("a tool's own temporary is registered in its canonical context, nested in the run's, so a child's owned cache check holds",()=>{
  const {run,base,plan,own,cache}=environmentFixture(),planned=plan(base,{run});
  const env={...planned.env},scratch=join(planned.env.TMPDIR!,"conformance262","1");
  assert.equal(own(scratch,env),join(scratch,"tmp"));
  assert.equal(env.TMPDIR,join(scratch,"tmp"));
  const context=JSON.parse(env[ENVIRONMENT_CONTEXT]!);
  assert.equal(context.temporary.path,env.TMPDIR,"the context registers the TMPDIR its children get");
  assert.equal(context.temporary.enclosing.path,planned.temporary.path,"nested in the run's own temporary");
  assert.equal(context.report.ambient.TMPDIR,env.TMPDIR);
  // What the oracle dependency capture's package manager asks of a child, unchanged.
  assert.equal(cache(env,env.TMPDIR!).TMPDIR,env.TMPDIR);
  // A child that registers the same temporary again changes nothing.
  const child={...env};
  assert.equal(own(scratch,child),env.TMPDIR);
  assert.deepEqual(JSON.parse(child[ENVIRONMENT_CONTEXT]!).temporary,context.temporary);
  // The control: the same folder as TMPDIR, never registered, is refused by the same check.
  assert.throws(()=>cache({...planned.env,TMPDIR:env.TMPDIR},env.TMPDIR!),
    /owned Node cache temporary: canonical TMPDIR differs from its registered temporary/);
});

test("a temporary outside its run's registered one is refused, and outside a canonical context only TMPDIR changes",()=>{
  const {run,base,plan,exists,own}=environmentFixture(),planned=plan(base,{run}),outside=join(run,"elsewhere");
  const env={...planned.env};
  assert.throws(()=>own(outside,env),/a temporary of its own: .* is outside its run's registered temporary/);
  assert.equal(env.TMPDIR,planned.env.TMPDIR);
  assert.equal(env[ENVIRONMENT_CONTEXT],planned.env[ENVIRONMENT_CONTEXT],"a refusal leaves the context as it was");
  const plain:NodeJS.ProcessEnv={HOME:base.HOME,TMPDIR:"/tmp"};
  assert.equal(own(outside,plain),join(outside,"tmp"));
  assert.equal(plain.TMPDIR,join(outside,"tmp"));
  assert.equal(plain[ENVIRONMENT_CONTEXT],undefined);
  assert.ok(exists(join(outside,"tmp")));
});

test("a child's own temporary is made in its canonical context's and registered there; outside one, under the tool's own folder",()=>{
  const {run,base,plan,child:childTemporary,cache}=environmentFixture(),planned=plan(base,{run}),outside=join(run,"outside");
  const parent={...planned.env,NTS_CHECKERS:"1"},before=JSON.stringify(parent);
  const own=childTemporary(parent,outside,"agree-");
  assert.equal(JSON.stringify(parent),before,"the parent's environment is left as it was");
  assert.equal(dirname(own.dir),planned.env.TMPDIR,"made in the context's registered temporary, not under the tool's own folder");
  assert.equal(own.env.TMPDIR,join(own.dir,"tmp"));
  assert.equal(own.env.NTS_CHECKERS,"1");
  const context=JSON.parse(own.env[ENVIRONMENT_CONTEXT]!);
  assert.equal(context.temporary.path,own.env.TMPDIR);
  assert.equal(context.temporary.enclosing.path,planned.temporary.path);
  // The check a child that captures oracle dependencies makes, held.
  assert.equal(cache(own.env,own.env.TMPDIR!).TMPDIR,own.env.TMPDIR);
  assert.notEqual(childTemporary(parent,outside,"agree-").dir,own.dir,"each call makes a folder of its own");
  const plain=childTemporary({HOME:base.HOME,TMPDIR:"/tmp"},outside,"agree-");
  assert.equal(dirname(plain.dir),outside);
  assert.equal(plain.env.TMPDIR,join(plain.dir,"tmp"));
  assert.equal(plain.env[ENVIRONMENT_CONTEXT],undefined);
  assert.throws(()=>childTemporary({...planned.env,TMPDIR:undefined},outside,"agree-"),/names no TMPDIR/);
});

test("the oracle toolchain location is supplied by the tooling tree",()=>{
  const {run,base,plan}=environmentFixture();
  const configured=plan({...base,NTS_ORACLE_TYPESCRIPT:"/application/typescript"},{run,owned:{NTS_ORACLE_TYPESCRIPT:"/global/tsc"}});
  assert.equal(configured.env.NTS_ORACLE_TYPESCRIPT,oracle);
  assert.equal(configured.report.host.NTS_ORACLE_TYPESCRIPT,oracle);
  const child=plan(configured.env,{run});
  assert.equal(child.env.NTS_ORACLE_TYPESCRIPT,configured.env.NTS_ORACLE_TYPESCRIPT);
  assert.equal(child.report.canonical,true);
});

test("canonical environments leave Rust toolchain discovery to the working tree",()=>{
  const {run,base,plan}=environmentFixture();
  const parent=plan({...base,RUSTUP_TOOLCHAIN:'nightly'},{run});
  assert.equal(parent.env.RUSTUP_TOOLCHAIN,undefined);
  assert.equal(JSON.parse(parent.env[ENVIRONMENT_CONTEXT]!).owned.RUSTUP_TOOLCHAIN,undefined);
  const child=plan({...parent.env,RUSTUP_TOOLCHAIN:'nightly'},{run});
  assert.equal(child.env.RUSTUP_TOOLCHAIN,undefined);
  assert.equal(child.report.canonical,true);
});

test("only source-owned context grants gate capture policy and children retain its temporary identity",()=>{
  const {run,base,plan}=environmentFixture();
  const raw=plan({...base,NTS_ORACLE_DEPENDENCIES:JSON.stringify({admission:{kind:"gate"}})},{run,owned:{NTS_ORACLE_DEPENDENCIES:"raw owned values grant no capability"}});
  const standalone=JSON.parse(raw.env.NTS_ORACLE_DEPENDENCIES!);
  assert.deepEqual(standalone.admission,{kind:"standalone"});
  const gate=plan(raw.env,{run,oracleAdmissionContext:"gate"});
  const capability=JSON.parse(gate.env.NTS_ORACLE_DEPENDENCIES!);
  assert.deepEqual(capability.admission,{kind:"gate",temporary:runTemporaryIdentity(gate.temporary)});
  assert.equal(capability.directory,standalone.directory);
  const child=plan({...gate.env,NTS_ORACLE_DEPENDENCIES:"launcher cannot change the owned handoff"},{run});
  assert.equal(child.env.NTS_ORACLE_DEPENDENCIES,gate.env.NTS_ORACLE_DEPENDENCIES);
  assert.equal(child.report.host.NTS_ORACLE_DEPENDENCIES,child.env.NTS_ORACLE_DEPENDENCIES);
  const outside=plan(child.env,{run,oracleAdmissionContext:"standalone"});
  assert.deepEqual(JSON.parse(outside.env.NTS_ORACLE_DEPENDENCIES!).admission,{kind:"standalone"});
  assert.throws(()=>plan(base,{run,oracleAdmissionContext:"typo" as "gate"}),/invalid oracle admission context/);
});

test("tools omit undeclared oracle tools, reject missing declared tools and preserve owned handoffs",()=>{
  const {run,base,plan,write,mkdir}=environmentFixture(),root=join(run,'fixture');
  mkdir(root);write(join(root,'package.json'),JSON.stringify({type:'module'}));
  const absent=plan({...base,NTS_ORACLE_TYPESCRIPT:'/application/typescript'},{run,oracleRoot:root});
  assert.equal(absent.env.NTS_ORACLE_TYPESCRIPT,undefined);assert.equal(absent.report.host.NTS_ORACLE_TYPESCRIPT,null);
  const owned=plan(base,{run});
  const child=plan(owned.env,{run});assert.equal(child.env.NTS_ORACLE_TYPESCRIPT,oracle);
  const legacy={...owned.env},context=JSON.parse(legacy[ENVIRONMENT_CONTEXT]!);
  delete legacy.NTS_ORACLE_DEPENDENCIES;delete context.owned.NTS_ORACLE_DEPENDENCIES;
  context.report.host.NTS_ORACLE_DEPENDENCIES=null;legacy[ENVIRONMENT_CONTEXT]=JSON.stringify(context);
  const local=plan(legacy,{run,oracleRoot:root});
  assert.equal(local.env.NTS_ORACLE_TYPESCRIPT,undefined);assert.equal(local.env.NTS_ORACLE_DEPENDENCIES,undefined);
  write(join(root,'package.json'),JSON.stringify({type:'module',devDependencies:{typescript:'7.0.2'}}));
  assert.throws(()=>plan(base,{run,oracleRoot:root}),/declared oracle TypeScript capability is missing/);
});

test("upstream Rayon limits belong only to the measured compile environment",()=>{
  const {run,base,plan}=environmentFixture();
  const ordinary=plan({...base,RAYON_NUM_THREADS:"8"},{run});
  assert.equal(ordinary.env.RAYON_NUM_THREADS,undefined);
  const counted=measuredCompileEnvironment(ordinary.env);
  assert.equal(counted.RAYON_NUM_THREADS,"1");
  assert.equal(ordinary.env.RAYON_NUM_THREADS,undefined);
  assert.throws(()=>assertLandingEnvironment({RAYON_NUM_THREADS:"1"}),/RAYON_NUM_THREADS/);
});

const noCall=(site:string)=>()=>{throw Error('unexpected '+site);};
function pinned(f:ReturnType<typeof environmentFixture>){
  return {prepare:f.plan,lifetime:noCall('temporary lifetime'),report:noCall('environment report'),
    home:noCall('host home'),runName:noCall('clock'),invoke:noCall('command')};
}

test('an inherited canonical command refuses a missing process view before creating its temporary',()=>{
  const f=environmentFixture();
  const parent=f.plan(f.base,{run:join(f.run,'parent'),owned:{NTS_HOST_OBSERVATIONS:f.observationPath}});
  const childRun=join(parent.temporary.path,'child');
  f.invalidateProcessUsers();
  assert.throws(()=>runPinnedEnvironment(['--pinned','never-started.sh'],{...parent.env,NTS_GATE_RUN_DIR:childRun},pinned(f)),
    /host observation processUsers is missing or invalid/);
  assert.equal(f.exists(childRun),false,'acquisition refused before even the requested run directory existed');
  assert.equal(f.exists(join(childRun,'tmp/oracle-dependencies')),false);
});

test('a canonical command refuses temporary disposal when its acquired process view becomes invalid',()=>{
  const f=environmentFixture(),run=join(f.run,'command');
  const owned=f.plan(f.base,{run,owned:{NTS_HOST_OBSERVATIONS:f.observationPath}});
  const base={...owned.env,NTS_GATE_RUN_DIR:run};
  const path=owned.temporary.path,tree=join(path,'owned-image/tree');
  f.mkdir(tree);f.put(tree,'directory',undefined,0o555);
  f.write(join(tree,'payload'),'image bytes');
  f.write(join(dirname(tree),'ready.json'),JSON.stringify({identity:'ready'}));
  f.write(join(dirname(tree),'semantic.json'),JSON.stringify({identity:'semantic'}));
  let acquired:typeof owned.observations|undefined,closed=false;
  assert.throws(()=>runPinnedEnvironment(['--pinned','red.sh'],base,{
    ...pinned(f),report:()=>{},
    lifetime(temporary,env,observations){
      assert.equal(temporary.path,path);assert.equal(env.HOME,owned.env.HOME);acquired=observations;
      return {close(green){
        assert.equal(green,false);closed=true;
        assertNoObservedProcessUsers(observations.processUsers([temporary.path]));
        assert.fail('invalid view must refuse before removal');
      }};
    },
    invoke(){
      assert.ok(acquired);
      f.invalidateProcessUsers();
      return {status:1,signal:null};
    },
  }),/host observation processUsers is missing or invalid/);
  assert.ok(closed);
  assert.equal(f.exists(join(owned.env.HOME!,'.cache/nts-gate/closed-temporaries')),false);
  assert.equal(f.read(join(tree,'payload')),'image bytes');assert.equal(f.stat(tree).mode,0o555);
  assert.deepEqual(JSON.parse(f.read(join(dirname(tree),'ready.json'))),{identity:'ready'});
  assert.deepEqual(JSON.parse(f.read(join(dirname(tree),'semantic.json'))),{identity:'semantic'});
});

test("canonical Git status keeps its index unchanged after a stat refresh",()=>{
  const {run,base,plan}=environmentFixture(),planned=plan({...base,GIT_OPTIONAL_LOCKS:'1'},{run});
  let index=0,mtime=0;
  const status=(env:NodeJS.ProcessEnv)=>{
    if(env.GIT_OPTIONAL_LOCKS==='1')index=mtime;
    return '';
  };
  mtime=946684800;
  assert.equal(status({...planned.env,GIT_OPTIONAL_LOCKS:'1'}),'');
  assert.equal(index,mtime,'the control refreshes the index');
  const refreshed=index;mtime=978307200;
  assert.equal(status(planned.env),'');
  assert.equal(index,refreshed,'canonical read-only status must not write the index');
  assert.equal(planned.env.GIT_OPTIONAL_LOCKS,'0');
});

test("different launcher ambients produce identical step environments",()=>{
  const {run,base,plan,exists}=environmentFixture();
  // No declared JDK is installed here (jdk.test.ts covers one that is), so
  // the launcher's JAVA_HOME is the host capability that passes through.
  const a=plan({...base,LANG:"en_US.UTF-8",NODE_OPTIONS:"--max-old-space-size=8192",JAVA_TOOL_OPTIONS:"-Xmx4g",DISPLAY:":99",LD_LIBRARY_PATH:"/one",PRIVATE_TOKEN:"secret one"},{run,jdkInstallations:[]});
  const b=plan({...base,LANG:"C",NODE_OPTIONS:"--no-warnings",JAVA_TOOL_OPTIONS:"-Xmx1g",WAYLAND_DISPLAY:"wayland-0",LD_PRELOAD:"/two",OTHER_SECRET:"secret two"},{run,jdkInstallations:[]});
  const withoutReport=(env:NodeJS.ProcessEnv)=>Object.fromEntries(Object.entries(env).filter(([name])=>name!==ENVIRONMENT_CONTEXT));
  assert.deepEqual(withoutReport(a.env),withoutReport(b.env));
  assert.equal(a.report.canonical,true);assert.equal(b.report.canonical,true);
  assert.equal(a.env.TMPDIR,join(run,"tmp"));assert.ok(exists(a.env.TMPDIR));
  for (const [name,value] of Object.entries(FIXED_AMBIENT)) assert.equal(a.env[name],value);
  for (const name of ["NODE_OPTIONS","JAVA_TOOL_OPTIONS","DISPLAY","WAYLAND_DISPLAY","LD_PRELOAD","LD_LIBRARY_PATH","PRIVATE_TOKEN","OTHER_SECRET"]) assert.equal(a.env[name],undefined,name);
  assert.equal(a.report.host.JAVA_HOME,base.JAVA_HOME);assert.equal(a.report.host.CARGO_HOME,"/cargo");assert.equal(a.report.host.RUSTUP_HOME,"/rustup");
  let log="";reportEnvironment(a.report,text=>log+=text);
  assert.match(log,/PRIVATE_TOKEN/);assert.doesNotMatch(log,/secret one|8192|Xmx4g/);
  assert.doesNotMatch(JSON.stringify(a.report),/secret one|8192|Xmx4g/);
});

test("land refuses every verdict override by name, without its value",()=>{
  for (const name of ["NTS_RC_NAIVE","NTS_HASH_KEY","NTS_GATE_STEPS","NTS_JOBS","NTS_GATE_SLOTS","NTS_GATE_JOBS","NTS_DEX_METHOD_FLOOR","NTS_COREDUMPS","CARGO_PROFILE_DEV_DEBUG","CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS","RUSTFLAGS","RUSTUP_TOOLCHAIN",ENVIRONMENT_CONTEXT,ENVIRONMENT_EXPERIMENT,FIXTURE_DEPENDENCY_CACHE,
    "NTS_LAND_HOME","NTS_LAND_AUTHOR_BRANCH","NTS_LAND_AUTHOR_ADDRESS","NTS_LAND_TRAIN_MAX","NTS_LAND_LOCKED","NTS_LAND_ENTRY","NTS_LAND_FAST","NTS_LAND_SUBMISSION_UNIT","NTS_LAND_TRAIN_UNIT","NTS_LAND_TRAIN_DIRECTORY","NTS_LAND_TRAIN_TRACE"]) {
    assert.throws(()=>assertLandingEnvironment({[name]:"private-value"}),error=>{
      assert.match(String(error),new RegExp(name));assert.doesNotMatch(String(error),/private-value/);return true;
    });
  }
  assert.doesNotThrow(()=>assertLandingEnvironment({NTS_APPLE_SSH:"mac",NTS_TOOLING_SLICE:"step.slice",LANG:"C",NODE_OPTIONS:"--no-warnings"}));
});

// A fixed process hash key makes a program's probe work repeatable, which only
// a count (nts-bench sets one inside its counted bracket) may ask for: a
// verdict or a timing under a caller's key would be a different program's.
test("a caller's hash key reaches no gate step, and no standalone run accepts it",()=>{
  const {run,base,plan}=environmentFixture();
  const step=plan({...base,NTS_HASH_KEY:"0123456789abcdef"},{run});
  assert.equal(step.env.NTS_HASH_KEY,undefined);
  assert.equal(plan(step.env,{run}).env.NTS_HASH_KEY,undefined);
  assert.equal(step.report.canonical,true);
  assert.throws(()=>plan({...base,NTS_HASH_KEY:"0123456789abcdef"},{run,standalone:true}),/unknown standalone policy override: NTS_HASH_KEY/);
});

test("source-owned values survive the handoff without becoming experiments",()=>{
  const {run,base,plan,dependencyCache:cache}=environmentFixture();
  const source=plan(base,{run,owned:{...cache.owned,NTS_GATE_STEPS:"examples jvm",NTS_GATE_ACCEPT_SKIP:"on-device",CARGO_INCREMENTAL:"0",NTS_GATE_LOCK_FD:"8"}});
  assert.equal(source.report.canonical,true);
  const child=plan({...source.env,NTS_GATE_LOCK_FD:undefined},{run});
  assert.equal(child.env.NTS_GATE_STEPS,"examples jvm");assert.equal(child.env.CARGO_INCREMENTAL,"0");assert.equal(child.env.NTS_GATE_LOCK_FD,undefined);
  for(const [name,value] of Object.entries(cache.owned)){
    assert.equal(child.env[name],value);
    assert.equal(JSON.parse(child.env[ENVIRONMENT_CONTEXT]!).owned[name],value);
  }
  assert.equal(child.report.canonical,true);
  assert.equal(child.report.ambient.NODE_OPTIONS,null);
});

test("named standalone experiments remain non-canonical through children",()=>{
  const {run,base,plan}=environmentFixture();
  const manual=plan({...base,NTS_BACKEND:"jvm",NTS_COREDUMPS:"1"},{run,standalone:true});
  assert.equal(manual.report.canonical,false);assert.equal(manual.env.NTS_COREDUMPS,"1");
  assert.deepEqual(manual.report.experiments.map(e=>e.name).sort(),["NTS_BACKEND","NTS_COREDUMPS"]);
  assert.equal(plan(manual.env,{run}).report.canonical,false);
  assert.throws(()=>plan({...base,NTS_MISSPELLED_POLICY:"1"},{run,standalone:true}),/unknown standalone policy override: NTS_MISSPELLED_POLICY/);
});

test("a run's memory: a step's started job is a parent handoff, a shell's rank is discarded, a launcher's line is an experiment",()=>{
  const {run,base,plan}=environmentFixture(),job="0b8d6a2c-3f4e-4a5b-9c6d-7e8f9a0b1c2d";
  // Neither is verdict policy a landing refuses: the one is a run's handoff to
  // the tools in its steps, the other a launcher's code gives.
  assert.doesNotThrow(()=>assertLandingEnvironment({NTS_MACHINE_JOB:job,NTS_MEMORY_PRIORITY:"landing"}));
  const launcher={...base,NTS_MEMORY_PRIORITY:"landing",NTS_MACHINE_JOB:job,NTS_TOOLING_SLICE:"unowned.slice"};
  const shell=plan(launcher,{run,standalone:true});
  assert.deepEqual([shell.env.NTS_MEMORY_PRIORITY,shell.env.NTS_MACHINE_JOB,shell.env.NTS_TOOLING_SLICE],
    [undefined,undefined,undefined],"a shell's own never reaches the run");
  assert.ok(shell.report.dropped.includes("NTS_MEMORY_PRIORITY"),"and its priority is named as discarded");
  assert.equal(shell.report.canonical,true);
  const old=plan({...launcher,[ENVIRONMENT_EXPERIMENT]:"today"},{run,standalone:true});
  assert.deepEqual([old.env.NTS_MEMORY_PRIORITY,old.env.NTS_MACHINE_JOB,old.env.NTS_TOOLING_SLICE],
    [undefined,undefined,undefined],"the earlier environment experiment also drops the handoffs");
  // The launcher's code gives it, and the run's children keep it.
  const landing=plan(base,{run,owned:{NTS_MEMORY_PRIORITY:"landing"}});
  assert.equal(landing.report.canonical,true);
  const step=plan(landing.env,{run,owned:{NTS_MACHINE_JOB:job}});
  assert.deepEqual([step.env.NTS_MEMORY_PRIORITY,step.env.NTS_MACHINE_JOB],["landing",job]);
  assert.equal(step.report.canonical,true);
  // Another line, from a launcher, is an experiment; from a test's code it is not.
  const ledger=plan({...base,NTS_MEMORY_LEDGER:join(run,"ledger")},{run,standalone:true});
  assert.equal(ledger.report.canonical,false);
  assert.deepEqual(ledger.report.experiments.map(e=>e.name),["NTS_MEMORY_LEDGER"]);
  assert.equal(plan(base,{run,owned:{NTS_MEMORY_LEDGER:join(run,"ledger")}}).report.canonical,true);
});

// #1573: under admit.ts, run.mjs kept its launcher's job but not that job's
// slice, so its step slices sat outside the job that named them, and an
// oracle entry under them refused the handoff. Keep this guard.
test("a gate run keeps its launcher's job with the slice that job measures, so its step slices nest inside the job",()=>{
  const {run,base,plan}=environmentFixture(),job="0b8d6a2c-3f4e-4a5b-9c6d-7e8f9a0b1c2d",slice="nts-r0a1b2c3d.slice";
  // As run.mjs plans its run: the handoff is owned, through gateEnvironment,
  // the seam a runner fixture overrides to give the run its own observations.
  const planRun=(launcher:NodeJS.ProcessEnv)=>plan(launcher,{run,standalone:true,owned:runParentHandoff(launcher)}).env;
  // admit.ts's handoff: the job and the slice it measures reach the run, and
  // the run's root slice (GateScopes, newToolingSlice) is a child of that slice.
  const admitted=planRun({...base,[JOB_ENV]:job,NTS_TOOLING_SLICE:slice});
  assert.deepEqual([admitted[JOB_ENV],admitted.NTS_TOOLING_SLICE],[job,slice]);
  assert.match(newToolingSlice(false,admitted,"agent"),/^nts-r0a1b2c3d-r[a-z0-9]{8}\.slice$/);
  // Control, unadmitted: no job, and the run roots in its rank's slice as before.
  const plain=planRun(base);
  assert.deepEqual([plain[JOB_ENV],plain.NTS_TOOLING_SLICE],[undefined,undefined]);
  assert.ok(newToolingSlice(false,plain,"agent").startsWith(RANK_SLICES.agent.slice(0,-6)+"-r"));
  // A slice without a job is no handoff.
  assert.equal(planRun({...base,NTS_TOOLING_SLICE:slice}).NTS_TOOLING_SLICE,undefined);
  // A job without its slice, or with an invalid one, is refused by name
  // (run-parent-handoff.test.ts proves the runner publishes it).
  assert.throws(()=>runParentHandoff({...base,[JOB_ENV]:job}),
    (error:unknown)=>error instanceof ToolingInstrumentError&&error.message.includes(`${JOB_ENV}=${job} comes without NTS_TOOLING_SLICE`));
  assert.throws(()=>runParentHandoff({[JOB_ENV]:job,NTS_TOOLING_SLICE:"unowned.slice"}),
    (error:unknown)=>error instanceof ToolingInstrumentError&&error.message.includes("names its slice wrongly"));
});

test("a fixture that names a memory priority names the slice its runs nest in",()=>{
  const {run,base,plan,observationPath}=environmentFixture(),memory={NTS_HOST_OBSERVATIONS:observationPath};
  // Its priority orders only its own ledger: unplaced, its run's slices would
  // be rank roots at that rank's real CPU weight.
  for(const rank of ["full-check","landing"])assert.throws(()=>plan(base,{run,owned:{...memory,NTS_MEMORY_PRIORITY:rank}}),
    new RegExp(`a fixture's owned NTS_MEMORY_PRIORITY=${rank} needs an owned NTS_TOOLING_SLICE`));
  const slice="private-fixture.slice";
  assert.equal(plan(base,{run,owned:{...memory,NTS_MEMORY_PRIORITY:"full-check",NTS_TOOLING_SLICE:slice}}).env.NTS_TOOLING_SLICE,slice);
  // A real launcher's rank takes the machine's live observations and its rank's own place.
  assert.equal(plan(base,{run,owned:{NTS_MEMORY_PRIORITY:"full-check"}}).env.NTS_MEMORY_PRIORITY,"full-check");
});

test("the explicit old-environment comparison is never landing evidence",()=>{
  const {run,base,plan,dependency}=environmentFixture();
  const launcher={...base,[ENVIRONMENT_EXPERIMENT]:"today",LANG:"en_US.UTF-8",NODE_OPTIONS:"--max-old-space-size=8192",UNRELATED_SECRET:"not for the report"};
  const old=plan(launcher,{run,standalone:true});
  assert.equal(old.report.canonical,false);assert.equal(old.env.NODE_OPTIONS,"--max-old-space-size=8192");
  assert.equal(old.env.TMPDIR,join(run,"tmp"));
  const expected:NodeJS.ProcessEnv={...launcher,TMPDIR:join(run,"tmp"),NODE_COMPILE_CACHE:join(home,".cache/nts/node-compile-cache/v1"),XDG_CACHE_HOME:join(base.HOME,".cache"),NTS_GATE_RUN_DIR:run,NTS_ORACLE_TYPESCRIPT:oracle};
  expected.NTS_ORACLE_DEPENDENCIES=JSON.stringify(dependency(source,join(run,'tmp','oracle-dependencies'),{kind:'standalone'},null,launcher,{owned:runTemporaryIdentity(old.temporary),home:base.HOME}));
  delete expected[ENVIRONMENT_EXPERIMENT];
  assert.deepEqual(Object.fromEntries(Object.entries(old.env).filter(([name])=>name!==ENVIRONMENT_CONTEXT)),expected);
  assert.deepEqual(old.report.dropped,[ENVIRONMENT_EXPERIMENT]);
  assert.doesNotMatch(JSON.stringify(old.report),/not for the report/);
  const child=plan(old.env,{run});assert.equal(child.report.canonical,false);assert.equal(child.env.LANG,"en_US.UTF-8");
});

test("temporary output cannot be assigned to tmpfs",()=>{
  const {plan}=environmentFixture();
  assert.throws(()=>plan({HOME:home},{run:"/tmp/nts-no-write"}),/must be under ~\/.cache/);
});

test("the declared capture owner survives a child's mock step environment",()=>{
  const {run,base,plan}=environmentFixture(),parent=plan(base,{run});
  const env=oracleStepEnvironment(parent.env,'tooling',true);
  const child=plan({...env,NTS_GATE_STEP:'typescript-cases'},{run});
  assert.equal(JSON.parse(child.env.NTS_ORACLE_DEPENDENCIES!).ownerStep,'tooling');
  assert.equal(child.report.host.NTS_ORACLE_DEPENDENCIES,child.env.NTS_ORACLE_DEPENDENCIES);
});

test("a step that declares no oracle use hands no capability, and every oracle entry under it refuses by its name",async()=>{
  const {run,base,plan}=environmentFixture(),parent=plan(base,{run});
  assert.ok(parent.env.NTS_ORACLE_DEPENDENCIES,"the control: a run carries a dependency candidate");
  const env=oracleStepEnvironment(parent.env,'records',false);
  assert.equal(env.NTS_ORACLE_DEPENDENCIES,undefined);
  const context=JSON.parse(env[ENVIRONMENT_CONTEXT]!);
  assert.equal(context.oracleDeclined,'records');
  assert.equal(context.owned.NTS_ORACLE_DEPENDENCIES,undefined);assert.equal(context.report.host.NTS_ORACLE_DEPENDENCIES,null);
  // A nested canonical child, even a source-owned one, inherits the decline
  // and never mints a fresh unsealed candidate.
  const child=plan({...env},{run,oracleRoot:source});
  assert.equal(child.env.NTS_ORACLE_DEPENDENCIES,undefined);
  assert.equal(JSON.parse(child.env[ENVIRONMENT_CONTEXT]!).oracleDeclined,'records');
  const named=/gate step records is treeOnly in tooling\/gate\/step-table\.mjs, which declares that it uses no oracle, but it started an oracle run/;
  assert.throws(()=>assertSealedOracleRun(child.env),named);
  await assert.rejects(sealOracleRun(child),named);
  assert.throws(()=>oracleEntryInputs(child.env,{}),named);
});

test("a failed Node heap reports its specific diagnostic",()=>{
  for (const message of ["FATAL ERROR: Reached heap limit Allocation failed - JavaScript heap out of memory","FATAL ERROR: Ineffective mark-compacts near heap limit", "Fatal process out of memory"]) assert.equal(nodeHeapOomReason(message),"Node/V8 heap out of memory diagnostic");
  assert.equal(nodeHeapOomReason("ordinary nonzero compiler result"),null);
});


test("the runner distinguishes completed verdicts from instruments",()=>{
  const heap="FATAL ERROR: Reached heap limit Allocation failed - JavaScript heap out of memory";
  assert.deepEqual(completedStep(0,null,''),{verdict:'PASS',reason:''});
  assert.deepEqual(completedStep(7,null,heap),{verdict:'FAIL',reason:'Node/V8 heap out of memory diagnostic; exit 7'});
  for(const [kind,reason,verdict] of [['memory-pressure','system pressure control','INSTRUMENT'],
    ['case-budget','named case exceeds the outcomes step budget','FAIL'],
    ['tooling-setup','oracle dependency seal changed: synthetic ready record','INSTRUMENT']] as const){
    const instrument={kind,reason};
    assert.deepEqual(completedStep(1,null,'',instrument),{verdict,reason,instrument});
    if(kind==='tooling-setup')assert.equal(instrumentPolicy(kind)?.disposition,'operator-hold');
  }
  for(const [status,completedFailures]of [[0,0],[1,0],[0,1],[1,1]] as const){
    const verdict=completedFailures?'FAIL':'NOT RUN',reason='unfinished work with retained results';
    const frame={version:1,kind:'hung',verdict,step:'rustfmt',attempt:'/virtual/run',reason,completedFailures};
    const receipt=readStepInstrument('/virtual/frame','rustfmt','/virtual/run',()=>JSON.stringify(frame));
    assert.deepEqual(completedStep(status,null,'',receipt),{verdict,reason,instrument:frame});
  }
  const invalid={kind:'invalid-instrument',reason:'invalid instrument result for rustfmt'} as const;
  assert.throws(()=>readStepInstrument('/virtual/frame','rustfmt','/virtual/run',()=>JSON.stringify({kind:'unknown'})),
    /invalid instrument result for rustfmt/);
  assert.deepEqual(completedStep(0,null,'',invalid),{verdict:'INSTRUMENT',reason:invalid.reason,instrument:invalid});
});

test("a nested pinned entry cannot take ownership of its parent step's scratch",()=>{
  const f=environmentFixture(),parent=f.plan(f.base,{run:f.run});
  assert.throws(()=>runPinnedEnvironment(['--pinned','not-a-script'],{...parent.env,NTS_GATE_STEP:'tooling'},pinned(f)),/nested pinned gate entry/);
  assert.ok(f.exists(parent.env.TMPDIR!));
});

test('the runner preserves typed parent capture failures before launching any step',()=>{
  for(const failure of [new ToolingInstrumentError('tooling-setup','oracle dependency seal changed: parent control'),
    new CaseBudgetError('parent capture budget control')]){
    const kind=failure instanceof CaseBudgetError?'case-budget':'tooling-setup',reason=String(failure);
    assert.deepEqual(failedParentCapture(failure),{verdict:kind==='case-budget'?'FAIL':'INSTRUMENT',reason,instrument:{kind,reason}});
    assert.equal(instrumentPolicy(kind)?.disposition==='operator-hold',kind==='tooling-setup');
  }
});

test('preparation exports cannot become compatibility owners for host utilities',async()=>{
  const preparation=await import('./canonical-environment.ts');
  for(const name of Object.keys(hostEnvironmentAuthority))
    assert.equal(Object.hasOwn(preparation,name),false,name+' has only its host utility owner');
});

for(const changed of ['directory','birth'] as const)test('a resolution scope refuses a changed '+changed+' before reuse',()=>{
  const f=environmentFixture(),planned=f.plan(f.base,{run:f.run});
  const owner=JSON.parse(planned.env[ENVIRONMENT_CONTEXT]!).resolutionOwner;
  assert.equal(f.resolutionDirectory(owner),join(planned.temporary.path,'oracle-resolution','node-26.13.0'));
  assert.equal(owner.birth,f.processIdentity.birth);
  if(changed==='birth')assert.throws(()=>f.resolutionDirectory({...owner,birth:'0'}),/oracle resolution run owner is missing or changed/);
  else{
    f.replaceDirectory(owner.root.path);
    assert.throws(()=>f.resolutionDirectory(owner),/oracle resolution run root changed/);
  }
});

test('unsealed contexts keep dependency-image reuse separate from fresh resolution scopes',()=>{
  const f=environmentFixture(),parent=f.plan(f.base,{run:f.run});
  const child=f.plan(parent.env,{run:join(f.run,'child')});
  assert.equal(JSON.parse(child.env.NTS_ORACLE_DEPENDENCIES!).directory,JSON.parse(parent.env.NTS_ORACLE_DEPENDENCIES!).directory);
  const before=JSON.parse(parent.env[ENVIRONMENT_CONTEXT]!).resolutionOwner,after=JSON.parse(child.env[ENVIRONMENT_CONTEXT]!).resolutionOwner;
  assert.notEqual(f.resolutionDirectory(before),f.resolutionDirectory(after));
  assert.equal(after.root.path,join(child.temporary.path,'oracle-resolution'));
});

test('an absent resolution scope has a named refusal',()=>{
  assert.throws(()=>environmentFixture().resolutionDirectory(undefined),/oracle resolution run owner is missing or changed/);
});
