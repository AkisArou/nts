import assert from 'node:assert/strict';
import {test} from 'node:test';
import {fileURLToPath} from 'node:url';
import {OracleFilesystem} from '../differential/oracle-filesystem.ts';
import {setupOracleTestEnvironment,oracleTestEnvironment} from '../differential/oracle-test-fixture.ts';
import {spawnSync} from 'node:child_process';
import {copyFileSync,existsSync,mkdirSync,readFileSync,rmSync,symlinkSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {createRequire} from 'node:module';
import {assertTestArtifact,assertTestInvocation,assertTestProfileManifest,assertPreparedInnerTests,runTestProfile,testInvocation,TEST_PROFILE_MANIFEST,TEST_ROUTES} from './test-profile.ts';
import * as profileOwner from './test-profile.ts';
import {standalonePolicy} from './canonical-environment.ts';
import {inspectCargoTestCalls,inspectShellCargoTests} from './test-profile-audit.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {newTestScratch} from './test-scratch.ts';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {moduleClosure} from './module-closure.ts';
import {inspectRecordPublications} from './test-readiness.ts';
import {ownMemory} from './test-memory.ts';
import {readStepInstrument} from './step-result.ts';
import {whileWaitingForDisk} from './disk-wait-fixture.ts';
import {fixtureCargoEvidence} from './cargo-artifact-fixture.ts';

const manifest=readFileSync(TEST_PROFILE_MANIFEST,'utf8');
for(const route of TEST_ROUTES)test(route+' waits for its disk floor before Cargo, through its actual command',async t=>{
  const root=newTestScratch('test-profile-disk');t.after(()=>rmSync(root,{recursive:true,force:true}));
  const capture=join(root,'cargo-started'),bin=join(root,'bin'),receipt=join(root,'result.json');mkdirSync(bin);
  writeFileSync(join(root,'Cargo.toml'),'[workspace]\n'+manifest.split(/(?=^\[)/m).find(part=>part.startsWith('[profile.nts-dev]')));
  writeFileSync(join(bin,'cargo'),`#!${process.execPath}\nrequire('node:fs').writeFileSync(${JSON.stringify(capture)},'started');process.exit(7);\n`,{mode:0o755});
  const memory=ownMemory(join(root,'owned'),{disk:{freeBytes:39*2**30,freeInodes:100}});
  const command=['test-profile.ts',route,...(route==='inner'?['--no-run']:[])];
  await whileWaitingForDisk(process.execPath,[new URL(command[0]!,import.meta.url).pathname,...command.slice(1)],{cwd:root,env:{...fixtureEnvironment(t),...memory,PATH:bin,CARGO_TARGET_DIR:join(root,'target'),CARGO_INCREMENTAL:undefined,NTS_TEST_PROFILE:undefined,NTS_GATE_STEP:'control',NTS_GATE_STEP_ATTEMPT:'disk',NTS_GATE_STEP_RESULT:receipt}},wait=>{
    assert.equal(wait.what,'the '+route+' Rust test build');assert.equal(wait.freeBytes,39*2**30);
    assert.equal(existsSync(capture),false,'the actual Cargo owner is not invoked before admission');
    assert.equal(existsSync(receipt),false,'a wait publishes no instrument');
  });
});

test('a real Rust compile error with ample owned disk stays a product failure',t=>{
  const root=newTestScratch('test-profile-compile-error');t.after(()=>rmSync(root,{recursive:true,force:true}));mkdirSync(join(root,'src'));
  const profile=manifest.split(/(?=^\[)/m).find(part=>part.startsWith('[profile.nts-dev]'));
  writeFileSync(join(root,'Cargo.toml'),'[package]\nname="disk-error-control"\nversion="0.0.0"\nedition="2024"\n[profile.release]\n'+profile);
  writeFileSync(join(root,'src/lib.rs'),'pub fn wrong() -> u32 { "wrong type" }\n');
  const receipt=join(root,'result.json'),memory=ownMemory(join(root,'owned'));
  const ran=spawnSync(process.execPath,[new URL('./test-profile.ts',import.meta.url).pathname,'workspace'],{cwd:root,encoding:'utf8',env:{...fixtureEnvironment(t),...memory,CARGO_TARGET_DIR:join(root,'target'),CARGO_INCREMENTAL:undefined,NTS_TEST_PROFILE:undefined,NTS_GATE_STEP:'tests',NTS_GATE_STEP_ATTEMPT:'compile',NTS_GATE_STEP_RESULT:receipt}});
  assert.equal(ran.status,101,ran.stdout+ran.stderr);assert.match(ran.stdout+ran.stderr,/error\[E0308\]/);
  assert.equal(readStepInstrument(receipt,'tests','compile'),undefined,'a compiler error emits no instrument authority');
});

test('the run seal verifier is a node-only leaf, so test entries cannot inherit launcher selection',()=>{
  assert.deepEqual(moduleClosure(['tooling/differential/oracle-seal/main.ts']),['tooling/differential/oracle-seal/main.ts']);
  const config=new OracleFilesystem().projectFor(fileURLToPath(new URL('../differential/oracle-seal/main.ts',import.meta.url)));
  assert.equal(config,fileURLToPath(new URL('../differential/oracle-seal/tsconfig.json',import.meta.url)));
  const project=JSON.parse(readFileSync(config,'utf8'));
  assert.deepEqual(project.files,['main.ts']);assert.deepEqual(project.include,[]);
});
for(const route of TEST_ROUTES)test(route+' checks the actual invocation against profile and incremental mutations',()=>{
  const invocation=testInvocation(route,[],{});
  assert.equal(invocation.env.CARGO_INCREMENTAL,'1');
  assert.equal(invocation.env.NTS_CHECKERS,'1');
  assert.doesNotThrow(()=>assertTestInvocation(invocation));
  const removed=invocation.args.filter((arg,index,all)=>arg!=='--profile'&&all[index-1]!=='--profile');
  assert.throws(()=>assertTestInvocation({...invocation,args:removed}),/--profile nts-dev/);
  assert.throws(()=>assertTestInvocation({...invocation,args:invocation.args.map(arg=>arg==='nts-dev'?'release':arg)}),/--profile nts-dev/);
  assert.throws(()=>assertTestInvocation({...invocation,env:{...invocation.env,CARGO_INCREMENTAL:'0'}}),/CARGO_INCREMENTAL=1/);
  const artifact={reason:'compiler-artifact',filenames:[join(invocation.profileDirectory,'deps/private')],profile:{test:true,debuginfo:0}};
  assert.equal(assertTestArtifact(invocation,artifact),true);
  for(const wrong of ['debug','release'])assert.throws(()=>assertTestArtifact(invocation,{...artifact,filenames:[join(invocation.profileDirectory,'..',wrong,'deps/private')]}),/artifact outside/);
  assert.throws(()=>assertTestArtifact(invocation,{...artifact,profile:{test:true,debuginfo:2}}),/debug info/);
});

test('manifest and caller conflicts cannot silently select another build',()=>{
  assertTestProfileManifest(manifest);
  for(const [before,after] of [['debug = 0','debug = 2'],['incremental = true','incremental = false'],['lto = false','lto = true']]){
    assert.throws(()=>assertTestProfileManifest(manifest.replace(before!,after!)),/manifest nts-dev/);
  }
  for(const env of [{CARGO_INCREMENTAL:'0'},{NTS_TEST_PROFILE:'release'},{CARGO_PROFILE_NTS_DEV_DEBUG:'2'},{RUSTFLAGS:'-Cdebuginfo=2'}]){
    assert.throws(()=>testInvocation('workspace',[],env),/Rust test profile/);
  }
  for(const args of [['--release'],['--profile','release'],['--profile=release'],['--config','profile.nts-dev.incremental=false']]){
    assert.throws(()=>testInvocation('inner',args,{}),/Rust test profile/);
  }
});

test('a tests-only gate run uses the workspace test compiler with no caller override',t=>{
  const {workspaceTestCompiler}=profileOwner;
  const root=newTestScratch('workspace-test-compiler');t.after(()=>rmSync(root,{recursive:true,force:true}));
  const target=join(root,'target'),stale=join(target,'release','nts'),fresh=join(target,'nts-dev','nts');
  for(const [path,contents] of [[stale,'stale release'],[fresh,'fresh workspace test compiler']] as const){
    mkdirSync(dirname(path),{recursive:true});writeFileSync(path,contents);
  }
  const env={},tests=[{name:'tests'}];
  const picked=workspaceTestCompiler(tests,env,root,[]);
  assert.equal(picked,fresh);
  assert.equal(readFileSync(picked,'utf8'),'fresh workspace test compiler');
  assert.deepEqual(standalonePolicy(env,{}),[]);
  assert.equal(workspaceTestCompiler([{name:'rust-inputs'}],env,root,[]),fresh);
  assert.throws(()=>workspaceTestCompiler(tests,{...env,CARGO_INCREMENTAL:'0'},root,[]),/Rust test profile: workspace requires CARGO_INCREMENTAL=1/);
  const alias=join(root,'build-alias');symlinkSync(target,alias);
  assert.equal(workspaceTestCompiler(tests,{NTS_BIN:join(alias,'nts-dev','nts')},root,[]),fresh);
  assert.equal(workspaceTestCompiler(tests,{NTS_BIN:stale},root,[]),undefined);

  const explicit={NTS_BIN:stale},owned:Record<string,string>={};
  const experiments=standalonePolicy(explicit,owned);
  assert.deepEqual(experiments,[{name:'NTS_BIN',value:stale}]);
  assert.equal(owned.NTS_BIN,stale);
  assert.equal(workspaceTestCompiler(tests,{...env,...owned},root,experiments),undefined);
  assert.equal(workspaceTestCompiler([...tests,{name:'build'},{name:'examples',nts:true}],{NTS_BIN:fresh},root,[]),undefined);
});

test('workspace test replay pins only the compiler proved by Cargo',async t=>{
  const root=newTestScratch('workspace-replay-pin');t.after(()=>rmSync(root,{recursive:true,force:true}));
  const target=join(root,'target'),compiler=join(target,'nts-dev','nts'),stale=join(target,'release','nts');
  const bin=join(root,'bin'),receipt=join(root,'cargo.json'),observation=join(root,'cargo-probe.json');
  mkdirSync(bin);
  for(const [path,value] of [[compiler,'warm stale profile'],[stale,'stale release']] as const){
    mkdirSync(dirname(path),{recursive:true});writeFileSync(path,'#!/bin/sh\nprintf "%s" '+JSON.stringify(value)+'\n',{mode:0o755});
  }
  writeFileSync(join(root,'Cargo.toml'),'[workspace]\n'+manifest.split(/(?=^\[)/m).find(part=>part.startsWith('[profile.nts-dev]')));
  writeFileSync(join(bin,'rustup'),'#!/bin/sh\nprintf \'no overrides\\n\'\n',{mode:0o755});
  writeFileSync(join(bin,'cargo'),`#!${process.execPath}
const {spawnSync}=require('node:child_process'),{writeFileSync}=require('node:fs');
${fixtureCargoEvidence}
const binary=fixtureTarget('nts','bin');
if(process.argv[2]==='metadata'){fixtureMetadata([binary]);process.exit(0);}
const {durableRecord}=require(${JSON.stringify(new URL('./durable-record.ts',import.meta.url).pathname)});
const compiler=${JSON.stringify(compiler)},probe=process.env.NTS_BIN??${JSON.stringify(stale)};
const tried=spawnSync(probe,[]);
durableRecord(${JSON.stringify(observation)},{probe,failure:tried.error?.code});
writeFileSync(compiler,'#!/bin/sh\\nprintf fresh\\n');
const executable=process.env.TEST_WRONG_COMPILER?compiler+'-other':compiler;
if(executable!==compiler)writeFileSync(executable,'another fixture executable');
fixtureArtifact(binary,executable,{executable});
console.log(JSON.stringify({reason:'build-finished',success:true}));
`,{mode:0o755});
  const env={...fixtureEnvironment(t),...ownMemory(join(root,'owned')),PATH:bin,CARGO_TARGET_DIR:target,CARGO_INCREMENTAL:undefined,NTS_BIN:undefined};
  const evidence={artifacts:receipt,replayCompiler:true};
  assert.equal(await runTestProfile('workspace',[],env,root,evidence),0);
  const attempted=JSON.parse(readFileSync(observation,'utf8'));
  assert.match(attempted.probe,/NTS_BIN-unavailable-before-replay.*tooling\/gate\/test-profile\.ts$/);
  assert.equal(attempted.failure,'ENOENT','Cargo cannot fall back to either stale binary');
  const invocation=testInvocation('workspace',[],env,root);
  const pin=profileOwner.pinWorkspaceTestCompiler(invocation,receipt);
  try{
    writeFileSync(compiler,'#!/bin/sh\nprintf replaced\n');
    const replay=spawnSync(pin.paths.nts!,[],{encoding:'utf8'});
    assert.equal(replay.status,0,replay.stderr);
    assert.equal(replay.stdout,'fresh');
    assert.throws(()=>profileOwner.pinWorkspaceTestCompiler(invocation,receipt),/compiler changed while staging binary pin/);
  }finally{pin.release();}
  const missing=join(root,'missing.json'),rows=JSON.parse(readFileSync(receipt,'utf8'));
  delete rows.workspaceCompiler;writeFileSync(missing,JSON.stringify(rows));
  assert.throws(()=>profileOwner.pinWorkspaceTestCompiler(invocation,missing),/Cargo receipt does not name this compiler/);
  await assert.rejects(runTestProfile('workspace',[],{...env,TEST_WRONG_COMPILER:'1'},root,evidence),/Cargo did not report the workspace NTS_BIN/);
});

for(const route of TEST_ROUTES)test(route+' executes Cargo through the owner with artifact evidence',t=>{
  const selection=route==='inner'?['--no-run']:[];
  const root=newTestScratch('test-profile-route');t.after(()=>rmSync(root,{recursive:true,force:true}));
  const bin=join(root,'bin'),capture=join(root,'capture.json');mkdirSync(bin);
  writeFileSync(join(root,'Cargo.toml'),'[workspace]\n'+manifest.split(/(?=^\[)/m).find(part=>part.startsWith('[profile.nts-dev]')));
  writeFileSync(join(bin,'cargo'),`#!${process.execPath}
const {durableRecord}=require(${JSON.stringify(new URL('./durable-record.ts',import.meta.url).pathname)});durableRecord(${JSON.stringify(capture)},{args:process.argv.slice(2),incremental:process.env.CARGO_INCREMENTAL,checkers:process.env.NTS_CHECKERS});
console.log(JSON.stringify({reason:'compiler-artifact',filenames:[${JSON.stringify(join(root,'target/nts-dev/deps/private'))}],profile:{test:true,debuginfo:0}}));
process.exit(7);
`,{mode:0o755});
  writeFileSync(join(bin,'rustup'),'#!/bin/sh\nprintf \'no overrides\\n\'\n',{mode:0o755});
  const artifacts=join(root,'artifacts.json');
  const result=spawnSync(process.execPath,[new URL('./test-profile.ts',import.meta.url).pathname,'--artifacts',artifacts,route,...selection],{cwd:root,encoding:'utf8',env:{...fixtureEnvironment(t),PATH:bin,NTS_TEST_PROFILE:undefined,CARGO_INCREMENTAL:undefined,CARGO_TARGET_DIR:join(root,'target')}});
  assert.equal(result.status,7,result.stdout+result.stderr);
  const actual=JSON.parse(readFileSync(capture,'utf8'));
  assert.deepEqual(actual,{args:testInvocation(route,selection,{}).args,incremental:'1',checkers:'1'});
  const reported=JSON.parse(readFileSync(artifacts,'utf8'));
  assert.equal(reported.version,2);assert.equal(reported.status,7);assert.equal(reported.buildFinished,false);assert.deepEqual(reported.artifacts,[]);assert.deepEqual(reported.buildScripts,[]);
  rmSync(capture);
  const refused=spawnSync(process.execPath,[new URL('./test-profile.ts',import.meta.url).pathname,route],{cwd:root,encoding:'utf8',env:{...fixtureEnvironment(t),PATH:bin,CARGO_INCREMENTAL:'0'}});
  assert.equal(refused.status,2,refused.stdout+refused.stderr);
  assert.match(refused.stderr,/CARGO_INCREMENTAL=1/);
  assert.equal(existsSync(capture),false,'a conflict refuses before Cargo starts');
  writeFileSync(join(bin,'cargo'),`#!${process.execPath}\nprocess.exit(0);\n`,{mode:0o755});
  const empty=spawnSync(process.execPath,[new URL('./test-profile.ts',import.meta.url).pathname,route,...selection],{cwd:root,encoding:'utf8',env:{...fixtureEnvironment(t),PATH:bin,CARGO_INCREMENTAL:undefined}});
  assert.equal(empty.status,2,empty.stdout+empty.stderr);
  assert.match(empty.stderr,/produced no compiler-artifact evidence/);
});

test('the actual frontend shell entry reaches the shared Cargo owner',t=>{
  const root=newTestScratch('frontend-test-profile');t.after(()=>rmSync(root,{recursive:true,force:true}));
  const tree=join(root,'tree'),bin=join(root,'bin'),capture=join(root,'capture.json');
  copyModuleClosure(['tooling/gate/test-profile.ts'],tree);
  copyFileSync(new URL('./all.sh',import.meta.url),join(tree,'tooling/gate/all.sh'));
  mkdirSync(bin);mkdirSync(join(tree,'compiler/frontend-tsrs'),{recursive:true});
  writeFileSync(join(tree,'compiler/frontend-tsrs/vendor.ts'),'// private vendor input control\n');
  writeFileSync(join(tree,'compiler/frontend-tsrs/private.test.ts'),"import {test} from 'node:test';test('private vendor test',()=>{});\n");
  writeFileSync(join(bin,'cargo'),`#!${process.execPath}
const {durableRecord}=require(${JSON.stringify(new URL('./durable-record.ts',import.meta.url).pathname)});durableRecord(${JSON.stringify(capture)},{args:process.argv.slice(2),incremental:process.env.CARGO_INCREMENTAL});
console.log(JSON.stringify({reason:'compiler-artifact',filenames:[${JSON.stringify(join(tree,'target/nts-dev/deps/private'))}],profile:{test:true,debuginfo:0}}));process.exit(7);
`,{mode:0o755});
  const ran=spawnSync('sh',[join(tree,'tooling/gate/all.sh'),'--call','frontend-tsrs'],{cwd:tree,encoding:'utf8',env:{...fixtureEnvironment(t),PATH:[bin,dirname(process.execPath),'/usr/bin'].join(':'),CARGO_INCREMENTAL:undefined,NTS_JOBS:undefined,CARGO_TARGET_DIR:join(tree,'target')}});
  assert.equal(ran.status,7,ran.stdout+ran.stderr);
  assert.deepEqual(JSON.parse(readFileSync(capture,'utf8')),{args:testInvocation('frontend',[],{}).args,incremental:'1'});
});

test('real Cargo artifact reports end before a test can print its own JSON',t=>{
  const root=newTestScratch('test-profile-json-output');t.after(()=>rmSync(root,{recursive:true,force:true}));
  mkdirSync(join(root,'src'));
  const profile=manifest.split(/(?=^\[)/m).find(part=>part.startsWith('[profile.nts-dev]'));
  writeFileSync(join(root,'Cargo.toml'),'[package]\nname="profile-output"\nversion="0.0.0"\nedition="2024"\n'+profile);
  writeFileSync(join(root,'build.rs'),'fn main() { std::fs::write(std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("owned-input"), "generated").unwrap(); }\n');
  const output='{"reason":"compiler-artifact","filenames":["/subject-output"],"profile":{"debuginfo":2}}';
  writeFileSync(join(root,'src/lib.rs'),'#[test] fn prints_json() { println!("\\n{}", r#"'+output+'"#); }\n');
  const artifacts=join(root,'artifacts.json');
  const ran=spawnSync(process.execPath,[new URL('./test-profile.ts',import.meta.url).pathname,'--artifacts',artifacts,'workspace','--','--nocapture'],{cwd:root,encoding:'utf8',env:{...fixtureEnvironment(t),CARGO_TARGET_DIR:join(root,'target'),CARGO_BUILD_JOBS:'1',CARGO_INCREMENTAL:undefined,NTS_TEST_PROFILE:undefined}});
  assert.equal(ran.status,0,ran.stdout+ran.stderr);
  assert.ok(ran.stdout.includes(output),ran.stdout);
  assert.equal(existsSync(join(root,'target/debug')),false);
  const reported=JSON.parse(readFileSync(artifacts,'utf8'));assert.equal(reported.version,2);assert.equal(reported.buildNamespace,join(root,'target'));
  assert.ok(reported.buildScripts.some((row:{reason:string;package_id:string;out_dir:string})=>row.reason==='build-script-executed'&&row.package_id.includes('profile-output')&&existsSync(join(row.out_dir,'owned-input'))));
});

test('an unprepared inner differential invocation names its setup before Cargo or disk admission',t=>{
  const root=newTestScratch('unprepared-inner');t.after(()=>rmSync(root,{recursive:true,force:true}));
  const bin=join(root,'bin'),capture=join(root,'cargo.json');mkdirSync(bin);
  writeFileSync(join(bin,'cargo'),`#!${process.execPath}\nconst {durableRecord}=require(${JSON.stringify(new URL('./durable-record.ts',import.meta.url).pathname)});durableRecord(${JSON.stringify(capture)},{started:true});\n`,{mode:0o755});
  const ran=spawnSync(process.execPath,[new URL('./test-profile.ts',import.meta.url).pathname,'inner','-p','nts-differential'],{
    cwd:root,encoding:'utf8',env:{...fixtureEnvironment(t),PATH:bin,NTS_GATE_ENV_CONTEXT:undefined,NTS_ORACLE_DEPENDENCIES:undefined,NTS_BIN:undefined},
  });
  assert.equal(ran.status,2,ran.stdout+ran.stderr);
  assert.match(ran.stderr,/NOT MEASURED.*inner tests need prepared NTS_GATE_ENV_CONTEXT, NTS_ORACLE_DEPENDENCIES, NTS_BIN/);
  assert.match(ran.stderr,/node tooling\/gate\/inner\.ts --no-agree/);
  assert.equal(existsSync(capture),false,'preparation refuses before invoking Cargo');
});

test('an inner run accepts its complete seal and requires the executable in its selected profile',async t=>{
  await setupOracleTestEnvironment();
  const root=newTestScratch('prepared-inner');t.after(()=>rmSync(root,{recursive:true,force:true}));
  const target=join(root,'target'),compiler=join(target,'nts-dev/nts');mkdirSync(dirname(compiler),{recursive:true});
  writeFileSync(compiler,'#!/bin/sh\nexit 0\n',{mode:0o755});
  const env={...oracleTestEnvironment(t),NTS_BIN:compiler,CARGO_TARGET_DIR:target};
  const invocation=testInvocation('inner',[],env,root);
  assert.doesNotThrow(()=>assertPreparedInnerTests(invocation));
  assert.throws(()=>assertPreparedInnerTests({...invocation,env:{...env,NTS_BIN:join(root,'other-nts')}}),/inner NTS_BIN must name the compiler built by node tooling\/gate\/inner\.ts --no-agree/);
  rmSync(compiler);
  assert.throws(()=>assertPreparedInnerTests(invocation),/inner NTS_BIN is unavailable/);
});

test('doctest routes withhold the compiler, so no doc example can run a stale build; inner keeps it',()=>{
  const env={NTS_BIN:'/built/nts',NTS_SUITE_BIN:'/built/nts-suite',NTS_DOCTEST_CRATES:'nts-core'};
  for(const route of ['doctests','doctests-build'] as const){
    const invocation=testInvocation(route,[],env);
    assert.equal(invocation.env.NTS_BIN,undefined,route);
    assert.equal(invocation.env.NTS_SUITE_BIN,undefined,route);
    assert.equal(invocation.env.NTS_DOCTEST_CRATES,'nts-core',route);
  }
  assert.equal(env.NTS_BIN,'/built/nts','the caller environment is not mutated');
  assert.equal(testInvocation('inner',['--no-run'],env).env.NTS_BIN,'/built/nts');
  assert.equal(testInvocation('workspace',[],env).env.NTS_SUITE_BIN,'/built/nts-suite');
});

test('compile-only inner builds do not need runtime preparation and a test filter cannot pretend to be no-run',()=>{
  assert.doesNotThrow(()=>assertPreparedInnerTests(testInvocation('inner',['--no-run'],{})));
  assert.throws(()=>assertPreparedInnerTests(testInvocation('inner',['--','--no-run'],{})),/inner tests need prepared/);
  assert.throws(()=>assertPreparedInnerTests(testInvocation('inner',[],{NTS_GATE_ENV_CONTEXT:'{}',NTS_ORACLE_DEPENDENCIES:'{}',NTS_BIN:'/missing'})),/sealed oracle capability.*inner\.ts --no-agree/);
});

test('the source rule follows invocation values and wrappers, and parses shell commands',()=>{
  const {API}=createRequire(import.meta.url)('typescript/sync') as typeof import('typescript/sync'),api=new API();
  const inspect=(source:string)=>{const lease=api.createSourceFile('route.ts',source);try{return inspectCargoTestCalls('tooling/private.ts',source,lease.sourceFile);}finally{lease.dispose();}};
  try{
    for(const source of [
      'spawnSync("cargo", ["test", "--profile", "release"]);',
      'const args=["test"]; execFileSync("cargo",args);',
      'const tool="cargo"; spawn(tool,["test"]);',
      'function cargo(args){return spawnSync("cargo",args);} cargo(["test"]);',
      'const args=["test"]; { const args=["metadata"]; spawnSync("cargo",args); } spawnSync("cargo",args);',
      'spawnSync("cargo",[...args]);',
      'fixture.run("cargo", ["test"]);',
      'fixture.tool("cargo", "#!/bin/sh\\ncargo test --workspace\\n");',
    ])assert.ok(inspect(source).length,source);
    for(const source of [
      'const expected=["test"]; spawnSync("cargo",["metadata"]);',
      'fixture.tool("cargo", "#!/bin/sh\\n[ \\"$1\\" = fmt ] || exit 2\\necho \\"cargo test\\\"\\n");',
    ])assert.deepEqual(inspect(source),[],source);
    assert.equal(inspectShellCargoTests('tooling/private.sh','echo "cargo test"\n# cargo test\ncargo build\n').length,0);
    for(const source of ['cargo test --workspace','exec cargo test --workspace',"'cargo' 'test' --workspace"])
      assert.equal(inspectShellCargoTests('tooling/private.sh',source).length,1,source);
    const generated:string[]=[];
    inspectRecordPublications('tooling/private.test.ts','import {writeFileSync} from "node:fs"; writeFileSync("launcher.cjs", `const cp=require("node:child_process"); cp.spawnSync("cargo", ["test"]);`);',api,undefined,
      (text,tree)=>{generated.push(...inspectCargoTestCalls("tooling/private.test.ts",text,tree));});
    assert.equal(generated.length,1,'a generated launcher cannot bypass the invocation owner');
  }finally{api.close();}
});
