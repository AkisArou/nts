import { spawnTestUnit, startTestUnit, testUserManager } from "./test-unit.ts";
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {createHash,randomUUID} from 'node:crypto';
import {chmodSync,existsSync,mkdirSync,readFileSync,readdirSync,renameSync,rmSync,statSync,utimesSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {test,type TestContext} from 'node:test';
import {binaryPinDiagnostics,gateBinarySources,pinBinaries,observePinOwner,type PinOwnerObservation} from './binary-pins.ts';
import {build} from './build.ts';
import {compilerArtifact} from './cargo-artifact-receipts.ts';
import {fixtureCargoEvidence} from './cargo-artifact-fixture.ts';
import {TEST_PROFILE_MANIFEST} from './test-profile.ts';
import {processIdentity} from '../landing/lock.ts';
import {testScratch} from './test-scratch.ts';
import {count,type CountInput} from '../full-check/count.ts';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {copyModuleClosure,overrideStagedModule} from './module-closure-fixture.ts';
import {generatedJavaScript} from './generated-javascript.ts';
import {lockChild} from '../landing/lock-fixture.ts';
import {assignTestValues,fixtureEnvironment} from './test-environment.ts';
import { waitFor } from './test-wait.ts';
import {toolingSliceArgs} from './tooling-slice.ts';
import {fileInput,fixtureInput} from './reader-inputs/main.ts';
import {scratchRepo} from '../landing/scratch-repo.ts';
import {linkFixtureInputs} from '../conformance/fixture-workspace.ts';
import {sourceDigest} from '../bench/source-identity.ts';
import {benchmarkIdentities} from '../bench/case-inputs.ts';
import {readSnapshots,type CountVerdict} from '../records/native-counts.ts';
import {gateEnvironment} from './canonical-environment.ts';
import {gateFixtureMemory,writeGateFixtureScript} from './fixed-members-fixture.ts';
import {ownMemoryEnv,withoutHanded} from './test-memory.ts';

function fixture(t:TestContext){
  const cache=testScratch(t,'binary-pins'),root=join(cache,'nts-gate','bin-v2');mkdirSync(root,{recursive:true});
  const source=join(cache,'compiler');writeFileSync(source,'compiler');
  const hash=createHash('sha256').update('compiler').digest('hex');
  const bundle=createHash('sha256').update(JSON.stringify([['nts',hash]])).digest('hex');
  const acquire=(observe?:PinOwnerObservation)=>pinBinaries({root,hash,run:join(cache,'run'),binaries:{nts:source},observe,now:()=>0,wallNow:()=>100_000});
  const age=(dir:string,time:number)=>utimesSync(dir,new Date(time),new Date(time));
  const seed=(n:number)=>Array.from({length:n},(_,i)=>{
    const dir=join(root,i.toString(16).padStart(64,'0'));mkdirSync(dir,{recursive:true});writeFileSync(join(dir,'nts'),'old compiler');age(dir,i*1000);return dir;
  });
  return {cache,root,source,hash,bundle,acquire,age,seed};
}

test('the nightly build selection builds nts-bench and the pin includes its digest',async t=>{
  const f=fixture(t),suite=join(f.cache,'nts-suite'),bench=join(f.cache,'nts-bench');
  const effects:NonNullable<Parameters<typeof build>[3]>={
    remove:()=>assert.fail('no doctest receipt for these plans'),
    admit:async()=>assert.fail('no doctest build to admit'),
    runTests:async()=>assert.fail('no doctest prerequisites for these plans'),
    verifySources:(cwd,artifacts)=>{
      assert.equal(cwd,f.cache);
      assert.equal(artifacts[0]?.executable,bench);
    },
    cargo:async args=>{
      assert.deepEqual(args,['build','--profile','release','--message-format=json-render-diagnostics'],'the complete release workspace supplies the nightly pair');
      writeFileSync(bench,'count executable');
      const artifact={reason:'compiler-artifact' as const,package_id:'fixture',manifest_path:join(f.cache,'Cargo.toml'),
        target:{name:'nts-bench',kind:['bin'],src_path:join(f.cache,'main.rs')},filenames:[bench],executable:bench,
        profile:{test:false,debuginfo:0},fresh:false};
      return {status:0,signal:null,error:undefined,artifacts:[artifact]};
    },
  };
  assert.equal(existsSync(bench),false);
  assert.equal(await build(['--profile','release','--gate'],{NTS_GATE_STEPS:'build'},f.cache,effects),0);
  const pin=pinBinaries({
    root:f.root,hash:f.hash,run:join(f.cache,'run'),binaries:gateBinarySources(f.source,suite),
    now:()=>0,wallNow:()=>100_000,
  });

  try{
    assert.equal(pin.paths['nts-bench'],join(dirname(pin.paths.nts!),'nts-bench'));
    assert.equal(readFileSync(pin.paths['nts-bench']!,'utf8'),'count executable');
    assert.equal(pin.members['nts-bench'],createHash('sha256').update('count executable').digest('hex'));
  }finally{pin.release();}
});

test('arbitrary compiler stdout cannot supply a Cargo executable receipt',()=>{
  assert.equal(compilerArtifact('{not valid JSON'),undefined);
  assert.equal(compilerArtifact('{"reason":"compiler-artifact","executable":"/fake/nts"}'),undefined);
  assert.equal(compilerArtifact('{"reason":"compiler-artifact","package_id":oops'),undefined);
  assert.equal(compilerArtifact('{"reason":"compiler-artifact","package_id":"fixture"}'),undefined);
});

test('both Cargo receipt readers discriminate real artifacts from proc-macro stdout',t=>{
  const repo=scratchRepo(t,'build-proc-macro-output');
  const deceptive='{"reason":"compiler-artifact","target":{"name":"nts","kind":["bin"]},"executable":"/fake/nts"}';
  const framed=deceptive.replace('"target":','"package_id":"fixture","target":');
  const phantom=JSON.stringify({package_id:'phantom-package',reason:'compiler-artifact',manifest_path:join(repo.root,'Cargo.toml'),
    target:{name:'nts',kind:['bin'],src_path:join(repo.root,'src/nts.rs')},executable:'/fake/nts',filenames:['/fake/nts'],
    profile:{test:false,debuginfo:0},fresh:false});
  const profile=readFileSync(TEST_PROFILE_MANIFEST,'utf8').split(/(?=^\[)/m).find(part=>part.startsWith('[profile.nts-dev]'))!;
  const source='const _: &str = include_str!("../Cargo.lock");\nfixture_macro::emit!();\nfn main() {}\n';
  repo.commit({
    'Cargo.toml':'[package]\nname="build-output-fixture"\nversion="0.0.0"\nedition="2024"\n'+
      '[dependencies]\nfixture-macro={path="macros"}\n[[bin]]\nname="nts"\npath="src/nts.rs"\n[[bin]]\nname="nts-bench"\npath="src/bench.rs"\n'+profile,
    'Cargo.lock':'version = 4\n[[package]]\nname = "build-output-fixture"\nversion = "0.0.0"\ndependencies = ["fixture-macro"]\n'+
      '[[package]]\nname = "fixture-macro"\nversion = "0.0.0"\n',
    'macros/Cargo.toml':'[package]\nname="fixture-macro"\nversion="0.0.0"\nedition="2024"\n[lib]\nproc-macro=true\n',
    'macros/src/lib.rs':`use proc_macro::TokenStream;
#[proc_macro]
pub fn emit(_: TokenStream) -> TokenStream {
    println!("{}", r#"{not JSON"#);
    println!("{}", r#"${deceptive}"#);
    println!("{}", r#"${framed}"#);
    if std::env::var_os("PRINT_PHANTOM").is_some() {
        println!("{}", r#"${phantom}"#);
    }
    TokenStream::new()
}`,
    'src/nts.rs':source,'src/bench.rs':source,
    'tooling/cli/source-roots.txt':'nts: Cargo.lock src macros\nnts-bench: Cargo.lock src macros\npinned: third_party/node-source\n',
  },'compile-time stdout and binary coverage');
  const receipt=join(repo.root,'artifacts.json'),env=ownMemoryEnv(join(repo.dir,'machine'),repo.env);
  const run=(command:string,args:string[],arm:string)=>spawnSync(process.execPath,
    [fileURLToPath(new URL(command,import.meta.url)),...args],{cwd:repo.root,encoding:'utf8',
      env:{...env,CARGO_TARGET_DIR:join(repo.root,arm),CARGO_BUILD_JOBS:'1',PRINT_PHANTOM:arm==='phantom'?'1':undefined}});
  const readers=[
    {command:'./build.ts',args:['--profile','release']},
    {command:'./test-profile.ts',args:['--artifacts',receipt,'workspace','--no-run','--locked','--offline']},
  ];
  for(const {command,args} of readers){
    const ran=run(command,args,'target');
    assert.equal(ran.status,0,ran.stdout+ran.stderr);
    for(const noise of ['{not JSON',deceptive,framed])assert.ok(ran.stdout.includes(noise),ran.stdout);
    if(command==='./build.ts')assert.match(ran.stdout,/Binary source coverage: nts and nts-bench/);
    else {
      const saved=readFileSync(receipt,'utf8');
      assert.doesNotMatch(saved,/\/fake\/nts|"package_id":"fixture"/);
      rmSync(receipt);
    }
    const refused=run(command,args,'phantom');
    assert.equal(refused.status,2,refused.stdout+refused.stderr);
    assert.match(refused.stderr,/Cargo compiler-artifact: unknown resolved package phantom-package/);
    assert.equal(existsSync(receipt),false);
  }
});

test('the controller prepares a verified seed and runs count probes in the historical checkout',async t=>{
  const old=scratchRepo(t,'count-seed-old'),f=fixture(t),bench=join(f.cache,'nts-bench');
  const history=join(old.dir,'history'),caseDir=join(history,'benchmarks/cases/symbol-keyed-map');
  mkdirSync(caseDir,{recursive:true});
  old.git(['init','-q','-b','main'],history);
  writeFileSync(join(caseDir,'case.ts'),'export const run = () => 1;\n');
  const launchCase=join(history,'benchmarks/cases/startup-empty');
  mkdirSync(launchCase);
  writeFileSync(join(launchCase,'case.ts'),'export {};\n');
  copyModuleClosure([fixtureInput(new URL('../bench/native-counts.ts',import.meta.url),{
    dataNamespaces:{'benchmarks/cases':'historical seed fixture'},
  })],history);
  writeGateFixtureScript(join(history,'tooling/gate/all.sh'),`#!/bin/sh
if [ "$1" = --list ]; then
  printf '%s\\n' native-counts
  exit 0
fi
[ "$1" = --call ] && [ "$2" = native-counts ] || exit 96
exec node tooling/bench/native-counts.ts
`);
  // The fixture owns its count policy: the repository's approvals name real
  // cases, and its symbol-keyed-map is another source under the same name.
  const noApprovals='{"version":1,"acceptances":[]}\n';
  writeFileSync(join(history,'tooling/records/native-count-acceptances.json'),noApprovals);
  old.git(['add','-A'],history);
  const previous=old.commit({
    '.gitignore':'/node_modules\n/target/\n',
    'Cargo.lock':'# fixture lockfile\n',
    'tooling/gate/run.mjs':'throw Error("the historical runner cannot pin nts-bench");\n',
    'tooling/gate/build.ts':'throw Error("the historical build recipe cannot prepare a seed");\n',
    'tooling/bench/src/main.rs':'// The count executable supplies the counts for this fixture.\n',
    'tsconfig.fixtures.json':'{"compilerOptions":{"target":"ESNext","types":[],"noEmit":true}}',
  },'historical native counts',history);
  const measured=old.commit({'tooling/bench/src/main.rs':'// The measured count source.\n'},'update the count source',history);
  const controller=join(f.cache,'controller'),tree=join(f.cache,'tree'),target=join(f.cache,'target');
  mkdirSync(join(controller,'benchmarks/cases'),{recursive:true});
  old.git(['init','-q','-b','main'],controller);
  copyModuleClosure(['tooling/gate/run.mjs',fixtureInput(new URL('../bench/native-counts.ts',import.meta.url),{
    dataNamespaces:{'benchmarks/cases':'historical count probe fixture'},
  }),'tooling/gate/admit.ts','tooling/gate/affinity/main.ts','tooling/gate/worktree-index.ts','tooling/inputs/linker.ts',
    {kind:'file',url:fileInput(new URL('./pinned.sh',import.meta.url))}],controller);
  // The fixture links its own declared inputs and inherits the unit's affinity.
  for(const path of ['tooling/gate/affinity/main.ts','tooling/inputs/linker.ts'])
    overrideStagedModule(controller,path,staged=>generatedJavaScript(`export * from ${JSON.stringify(staged)};\n`));
  writeFileSync(join(controller,'tooling/records/native-count-acceptances.json'),noApprovals);
  old.git(['add','-A'],controller);
  old.git(['commit','-qm','controller harness'],controller);
  const harness=old.git(['rev-parse','HEAD'],controller);
  old.git(['fetch','-q',history,measured],controller);
  old.git(['worktree','add','--detach','-q',tree,measured],controller);
  linkFixtureInputs(new URL('../../',import.meta.url).pathname,tree,['node_modules']);
  linkFixtureInputs(new URL('../../',import.meta.url).pathname,controller,['node_modules']);
  // Model the enclosing tooling step even when invoked as a standalone test.
  const parent=gateEnvironment(old.env,{run:join(f.cache,'parent'),oracleRoot:tree,owned:{
    NTS_GATE_STEP:'tooling',NTS_MACHINE_JOB:'enclosing-tooling-run',
  }});
  const env=withoutHanded(parent.env);
  assignTestValues(env,{NTS_GATE_STEP:undefined,NTS_GATE_STEP_ATTEMPT:undefined,NTS_GATE_STEP_RESULT:undefined,
    NTS_GATE_STEP_MEMORY_BYTES:undefined,NTS_GATE_CASE_COSTS_DIR:undefined,NTS_GATE_SCOPE_EXPECTED:undefined});

  const bin=join(f.cache,'bin'),cargo=join(bin,'cargo'),gate=join(controller,'tooling/gate');
  mkdirSync(bin);
  writeFileSync(cargo,`#!${process.execPath}\n`+generatedJavaScript(`
import assert from 'node:assert/strict';
import {copyFileSync,mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
${fixtureCargoEvidence}
assert.equal(process.cwd(),${JSON.stringify(tree)});
const targets=['nts','nts-bench'].map(name=>fixtureTarget(name,'bin'));
if(process.argv[2]==='metadata'){fixtureMetadata(targets);process.exit(0);}
assert.deepEqual(process.argv.slice(2),['build','--profile','release','--message-format=json-render-diagnostics']);
assert.equal(process.env.NTS_GATE_STEP,undefined);
// It runs as a started job of its own, never inside the enclosing step's.
assert.notEqual(process.env.NTS_MACHINE_JOB,'enclosing-tooling-run');
const started=JSON.parse(readFileSync(join(process.env.NTS_MEMORY_LEDGER,'started',process.env.NTS_MACHINE_JOB+'.json'),'utf8'));
assert.match(started.what,/^pinned compiler preparation /);
const release=join(process.env.CARGO_TARGET_DIR,'release');
mkdirSync(release,{recursive:true});
writeFileSync(join(release,'nts'),'compiler');
copyFileSync(${JSON.stringify(bench)},join(release,'nts-bench'));
for (const row of targets) {
  const {name}=row;
  const executable=join(release,name);
  const inputs=[join(process.cwd(),'Cargo.lock')];
  if(name==='nts-bench')inputs.push(join(process.cwd(),'tooling/bench/src/main.rs'));
  writeFileSync(executable+'.d',executable+': '+inputs.join(' ')+'\\n');
  fixtureArtifact(row,executable,{executable});
}
`));
  chmodSync(cargo,0o755);

  const execute=(name:string,command:string[],steps='native-counts',base='seed')=>{
    const run=join(f.cache,name);
    const planned=gateEnvironment(env,{run,oracleRoot:tree,owned:{
      ...gateFixtureMemory(join(run,'observations'),tree),NTS_GATE_STEPS:steps,NTS_COUNT_BASE:base,NTS_COUNT_PROTOCOL:'1',
      NTS_GATE_TREE:tree,NTS_GATE_TARGET:target,CARGO_TARGET_DIR:target,PATH:bin+':'+old.env.PATH,
      NTS_BIN:join(target,'release/nts'),NTS_SUITE_BIN:join(target,'release/nts-suite'),
    }});
    const result=spawnTestUnit([...toolingSliceArgs(process.env,'agent'),`--unit=nts-test-count-seed-${randomUUID()}`,
      '--collect','--wait','--pipe','--quiet','-p','LimitCORE=0',`--working-directory=${tree}`,
      ...Object.entries(planned.env).filter(([,value])=>value!==undefined).map(([key,value])=>`--setenv=${key}=${value}`),
      '--',...command]);
    return {run,result};
  };
  const measure=(name:string,namedDigest:string,base='seed',fingerprint?:string)=>{
    writeFileSync(bench,'#!/usr/bin/env node\n'+generatedJavaScript(`
import assert from 'node:assert/strict';
import {writeFileSync} from 'node:fs';
const args=process.argv.slice(2),row=args.at(-1);
if(args[0]==='--help'){
  process.stdout.write('nts-bench --count-driver <file>\\n');
  process.exit(0);
}
if(${base !== 'seed'}){
  assert.equal(args[args.indexOf('--root')+1],${JSON.stringify(tree)});
  assert.equal(args[args.indexOf('--count-driver')+1],${JSON.stringify(join(controller,'tooling/bench/count-driver.ts'))});
  assert.doesNotMatch(process.env.PATH,/nts-count-probe-/);
  assert.equal(process.env.NTS_COUNT_PROBE_REDIRECT_RECEIPT,undefined);
}
const rows=[
  {version:1,status:'header',source_digest:${JSON.stringify(namedDigest)}},
  row==='startup-empty'?{version:1,status:'launch',row}:
    {version:1,status:'counted',row,cells:{'nts C':{instructions:12,reps:1},'nts LLVM':{instructions:9,reps:1}}}
];
writeFileSync(args[args.indexOf('--counts')+1],rows.map(value=>JSON.stringify(value)).join('\\n')+'\\n');
`));
    const request=base==='seed'?['--count-seed']:['--count-probe',join(controller,'tooling/bench/native-counts.ts'),
      fingerprint??readSnapshots(base).fingerprint];
    return execute(name,['sh',join(gate,'pinned.sh'),'--environment-ready',...request,measured],
      'native-counts',base);
  };
  const measuredDigest=sourceDigest(tree,measured,'nts-bench'),previousDigest=sourceDigest(tree,previous,'nts-bench');
  assert.notEqual(measuredDigest,previousDigest);
  const seeded=measure('seed',measuredDigest);
  assert.equal(seeded.result.status,0,seeded.result.stdout+seeded.result.stderr);
  const summary=JSON.parse(readFileSync(join(seeded.run,'summary.json'),'utf8'));
  assert.deepEqual(summary.requested,['native-counts']);
  assert.deepEqual(summary.identities.count_seed,{
    commit:measured,harness,build_recipe_sha256:createHash('sha256').update(readFileSync(join(gate,'build.ts'))).digest('hex'),
  });
  const pinned=join(dirname(summary.identities.nts.pinned),'nts-bench');
  assert.equal(summary.identities.nts.bundle.members['nts-bench'],createHash('sha256').update(readFileSync(pinned)).digest('hex'));
  const base=join(seeded.run,'native-counts','snapshot',measured);
  const snapshot=readSnapshots(base);
  assert.equal(snapshot.revision,measured);
  for(const backend of snapshot.snapshots.values())
    assert.deepEqual(backend.rows.map(row=>[row.path,row.value.commit]),[['benchmarks/cases/symbol-keyed-map',measured]]);
  const probe=measure('probe',measuredDigest,base);
  assert.equal(probe.result.status,0,probe.result.stdout+probe.result.stderr+
    (existsSync(join(probe.run,'native-counts.log'))?readFileSync(join(probe.run,'native-counts.log'),'utf8'):''));
  const probeSummary=JSON.parse(readFileSync(join(probe.run,'summary.json'),'utf8'));
  assert.deepEqual(probeSummary.identities.count_probe,summary.identities.count_seed);
  const provenance=JSON.parse(readFileSync(join(probe.run,'native-counts','provenance.json'),'utf8'));
  assert.equal(provenance.digest,sourceDigest(tree,measured,'nts-bench'));
  const row='benchmarks/cases/symbol-keyed-map';
  assert.equal(provenance.cases[row].source,(await benchmarkIdentities(tree,[row],f.cache)).get(row));
  assert.equal(provenance.driver.controller,old.git(['rev-parse',`${harness}:tooling/bench/count-driver.ts`],controller));
  assert.equal(provenance.driver.redirected,false);
  assert.equal(provenance.driver.redirects,undefined);
  assert.equal(provenance.snapshot,snapshot.fingerprint);
  assert.equal(old.git(['status','--porcelain'],tree),'');

  const launchOutput=join(f.cache,'launch-only','native-counts');
  const launcherPath=join(f.cache,'legacy-launcher'),legacyBench=join(f.cache,'legacy-nts-bench');
  writeFileSync(legacyBench,`#!${process.execPath}\n`+generatedJavaScript(`
import assert from 'node:assert/strict';
import {existsSync,writeFileSync} from 'node:fs';
import {dirname,join,relative} from 'node:path';
const args=process.argv.slice(2);
if(args[0]==='--help'){
  process.stdout.write('nts-bench --count\\n');
  process.exit(0);
}
assert.equal(args.at(-1),'startup-empty');
assert.equal(args.includes('--count-driver'),false);
const launcher=process.env.PATH.split(':')[0];
assert.match(relative(process.env.TMPDIR,launcher),/^native-counts-[^/]+\\/nts-count-probe-[^/]+$/);
assert.ok(existsSync(join(launcher,'node')));
const receipt=process.env.NTS_COUNT_PROBE_REDIRECT_RECEIPT;
assert.match(relative(launcher,receipt),/^row-[^/]+\\/redirects$/);
assert.ok(existsSync(dirname(receipt)));
writeFileSync(${JSON.stringify(launcherPath)},launcher);
const rows=[
  {version:1,status:'header',source_digest:${JSON.stringify(measuredDigest)}},
  {version:1,status:'launch',row:'startup-empty'},
];
writeFileSync(args[args.indexOf('--counts')+1],rows.map(value=>JSON.stringify(value)).join('\\n')+'\\n');
`),{mode:0o700});
  const launch=execute('launch-only',[process.execPath,join(controller,'tooling/bench/native-counts.ts'),
    '--probe',measured,'--base',base,'--snapshot-digest',snapshot.fingerprint,'--output',launchOutput,
    '--bench',legacyBench,'startup-empty'],'native-counts',base);
  assert.equal(launch.result.status,0,launch.result.stdout+launch.result.stderr);
  assert.equal(existsSync(readFileSync(launcherPath,'utf8')),false);
  assert.equal(existsSync(join(launchOutput,'snapshot')),false);
  assert.equal(JSON.parse(readFileSync(join(launchOutput,'provenance.json'),'utf8')).driver.redirects,0);
  const launchVerdict=JSON.parse(readFileSync(join(launchOutput,'verdict.json'),'utf8')) as CountVerdict;
  assert.equal(launchVerdict.verdict,'pass');
  assert.deepEqual(launchVerdict.backends.map(({backend,unmeasured})=>[backend,unmeasured]),
    ['c','llvm'].map(backend=>[backend,[{path:'benchmarks/cases/startup-empty',text:'a launch row, never counted'}]]));
  assert.equal(old.git(['status','--porcelain'],tree),'');

  const previousFingerprint='d'.repeat(64);
  const replaced=measure('replaced-base',measuredDigest,base,previousFingerprint);
  assert.notEqual(replaced.result.status,0);
  assert.match(readFileSync(join(replaced.run,'native-counts.log'),'utf8'),new RegExp(`snapshot digest ${snapshot.fingerprint}, expected ${previousFingerprint}`));
  const refused=measure('wrong-binary',previousDigest);
  assert.notEqual(refused.result.status,0,refused.result.stdout+refused.result.stderr);
  assert.match(readFileSync(join(refused.run,'native-counts.log'),'utf8'),/(startup-empty|symbol-keyed-map): nts-bench was built from sources other than this commit's/);
  assert.equal(existsSync(join(refused.run,'native-counts','snapshot')),false);

  const runner=[process.execPath,join(gate,'run.mjs'),'--count-seed'];
  const wrong=execute('wrong-commit',[...runner,previous]);
  assert.notEqual(wrong.result.status,0);
  assert.match(wrong.result.stdout,new RegExp(`expected a clean checkout of ${previous}, found ${measured}`));
  writeFileSync(join(tree,'benchmarks/cases/symbol-keyed-map/case.ts'),'export const run = () => 2;\n');
  const dirty=execute('dirty',[...runner,measured]);
  assert.notEqual(dirty.result.status,0);
  assert.match(dirty.result.stdout,/with 1 tracked edits/);
  for(const [steps,base] of [['build','seed'],['native-counts','wrong-base']] as const){
    const invalid=execute('invalid-'+base,[...runner,measured],steps,base);
    assert.equal(invalid.result.status,2);
    assert.match(invalid.result.stderr,/--count-seed needs the measured commit and a native-counts seed request/);
  }
});

function counted(f:ReturnType<typeof fixture>,observe?:PinOwnerObservation){
  return count({plan:'',local:[],remote:[],pulls:[],issues:[],worktrees:[],shared:f.cache,cache:f.cache,
    root:f.cache,main:null,verified:null,slices:[],activeUnits:[],now:0,pinOwnerObservation:observe},
  {'nts-gate':{kind:'kept',why:'fixture'}});
}

function stage(f:ReturnType<typeof fixture>,identity:string):string{
  const path=join(f.root,'.staging-v1-'+identity.replaceAll(' ','-')+'-'+randomUUID());
  mkdirSync(path);writeFileSync(join(path,'nts'),'partially copied compiler');return path;
}

test('dead and reused-birth stages are reclaimed while live stages remain named notices',t=>{
  const f=fixture(t),identity=processIdentity(process.pid)!;
  const dead=stage(f,'00000000-0000-0000-0000-000000000000 2147483647 1');
  const reused=stage(f,identity.replace(/ [0-9]+$/,' 0')),live=stage(f,identity);
  const held=f.acquire();
  assert.equal(existsSync(dead),false);assert.equal(existsSync(reused),false);assert.equal(existsSync(live),true);
  const report=binaryPinDiagnostics(f.root);assert.deepEqual(report.warnings,[]);
  assert.ok(report.notices.some(line=>line.includes(live)&&line.includes('live staging')));
  const result=counted(f);assert.equal(result.verdict,'PASS');assert.ok(result.notices?.some(line=>line.includes(live)));
  held.release();assert.equal(existsSync(live),true);
});

test('unknown, malformed and unsupported staging owners are kept and count names each',t=>{
  const f=fixture(t),identity=processIdentity(process.pid)!.replace(/ [0-9]+$/,' 0'),unknown=stage(f,identity);
  const malformed=join(f.root,'.staging-legacy'),future=join(f.root,'.staging-v2-unknown');
  mkdirSync(malformed);mkdirSync(future);
  const observe:PinOwnerObservation=(pid,birth)=>birth===identity?'unknown':observePinOwner(pid,birth);
  const held=f.acquire(observe),report=binaryPinDiagnostics(f.root,observe);
  for(const path of [unknown,malformed,future]){
    assert.equal(existsSync(path),true);assert.ok(report.warnings.some(line=>line.includes(path)));
    assert.ok(counted(f,observe).red.some(line=>line.includes(path)));
  }
  held.release();
});

test('staging reclamation rechecks the directory inode before removing it',t=>{
  const f=fixture(t),identity='00000000-0000-0000-0000-000000000000 2147483647 1',path=stage(f,identity);
  let replaced=false;
  const observe:PinOwnerObservation=(pid,birth)=>{
    if(birth===identity&&!replaced){renameSync(path,join(f.cache,'original-stage'));mkdirSync(path);writeFileSync(join(path,'replacement'),'keep');replaced=true;}
    return observePinOwner(pid,birth);
  };
  const held=f.acquire(observe);assert.equal(replaced,true);assert.equal(readFileSync(join(path,'replacement'),'utf8'),'keep');
  held.release();
});

test('oldest live pin survives eleven newer pins; next oldest unheld pin is pruned',t=>{
  const f=fixture(t),held=f.acquire(),oldest=join(f.root,f.bundle);f.age(oldest,0);
  const newer=f.seed(11);
  // Twelve folders exist before a later run starts. Its publication and
  // retention transaction must preserve the old executable, without touching it.
  writeFileSync(f.source,'later compiler');
  const later=pinBinaries({root:f.root,hash:createHash('sha256').update('later compiler').digest('hex'),run:join(f.cache,'later'),
    binaries:{nts:f.source},now:()=>0,wallNow:()=>100_000});
  assert.equal(readFileSync(join(oldest,'nts'),'utf8'),'compiler');
  assert.equal(existsSync(newer[0]!),false);
  for(const dir of newer.slice(1))assert.equal(existsSync(dir),true);
  assert.equal(existsSync(later.paths.nts!),true);
  held.release();assert.equal(existsSync(oldest),false,'ended runs no longer keep the oldest pin');
  later.release();
});

test('twelve folders with two held and ten unheld prune nothing',t=>{
  const f=fixture(t),held=f.acquire(),oldest=join(f.root,f.bundle);f.age(oldest,0);
  const newer=f.seed(10);writeFileSync(f.source,'later compiler');
  const later=pinBinaries({root:f.root,hash:createHash('sha256').update('later compiler').digest('hex'),run:join(f.cache,'later'),
    binaries:{nts:f.source},now:()=>0,wallNow:()=>100_000});
  for(const dir of [oldest,...newer])assert.equal(existsSync(dir),true);
  assert.equal(existsSync(later.paths.nts!),true);
  held.release();later.release();
});

test('the pre-lease count-only pruner cannot reach the sibling versioned cache',t=>{
  const f=fixture(t),held=f.acquire(),newer=f.seed(11),legacy=join(f.cache,'nts-gate','bin');
  mkdirSync(legacy,{recursive:true});
  for(let i=0;i<12;i++){const dir=join(legacy,i.toString(16).padStart(64,'0'));mkdirSync(dir);writeFileSync(join(dir,'nts'),'legacy compiler');f.age(dir,i*1000);}
  const hash='b'.repeat(64),dir=join(legacy,hash);mkdirSync(dir);f.age(dir,100_000);
  // The count-only pruning block from run.mjs before #907. The fixture supplies
  // its wall timestamp; every enumeration and removal is the original logic.
  const all = readdirSync(legacy).map((n) => ({ n, t: statSync(join(legacy, n)).mtimeMs })).sort((a, b) => b.t - a.t);
  utimesSync(dir, new Date(100_000), new Date(100_000));
  for (const old of all.slice(10)) if (old.n !== hash) rmSync(join(legacy, old.n), { recursive: true, force: true });
  assert.equal(readdirSync(legacy).length,10,'the old code really pruned its own cache');
  assert.equal(readFileSync(held.paths.nts!,'utf8'),'compiler');
  for(const pin of newer)assert.equal(existsSync(pin),true,'legacy pruning cannot reach a v2 folder');
  assert.equal(readdirSync(join(f.root,f.bundle,'holders')).length,1);
  held.release();
});

test('a provably gone PID is reclaimed and the old unheld folder pruned',t=>{
  const f=fixture(t),[oldest]=f.seed(11),directory=join(oldest!,'holders');mkdirSync(directory);
  const identity='00000000-0000-0000-0000-000000000000 2147483647 1';
  writeFileSync(join(directory,'dead.json'),JSON.stringify({version:1,run:'/old-run',token:'dead',identity,pid:2147483647}));
  f.age(oldest!,0);
  assert.equal(observePinOwner(2147483647,identity),'gone');
  const held=f.acquire();assert.equal(existsSync(oldest!),false);held.release();
});

test('a reused live PID does not preserve the former process birth',()=>{
  const identity=processIdentity(process.pid)!;assert.ok(identity);
  assert.equal(observePinOwner(process.pid,identity),'live');
  assert.equal(observePinOwner(process.pid,identity.replace(/ [0-9]+$/,' 0')),'gone');
});

test('unknown, corrupt and future holder state protects its pin and count names it',t=>{
  const f=fixture(t),old=f.seed(13),identity=processIdentity(process.pid)!.replace(/ [0-9]+$/,' 0');
  const rows=[{version:1,run:'/unknown-run',token:'unknown',identity,pid:process.pid},{version:2},null];
  for(const [i,row]of rows.entries()){
    mkdirSync(join(old[i]!,'holders'));writeFileSync(join(old[i]!,'holders','holder.json'),JSON.stringify(row));f.age(old[i]!,i*1000);
  }
  const observe:PinOwnerObservation=(pid,identity)=>identity===rows[0]!.identity?'unknown':observePinOwner(pid,identity),held=f.acquire(observe);
  for(const dir of old.slice(0,3))assert.equal(existsSync(dir),true);
  const warnings=binaryPinDiagnostics(f.root,observe).warnings;assert.equal(warnings.length,3);
  for(const dir of old.slice(0,3))assert.ok(warnings.some(line=>line.includes(dir)));
  // Production count uses the same diagnostics, including readable corrupt or
  // future leases. No count result grants deletion of these folders.
  const input:CountInput={plan:'',local:[],remote:[],pulls:[],issues:[],worktrees:[],shared:f.cache,
    cache:f.cache,root:f.cache,main:null,verified:null,slices:[],activeUnits:[],now:0,pinOwnerObservation:observe};
  const counted=count(input,{'nts-gate':{kind:'kept',why:'fixture cache'}});
  for(const dir of old.slice(0,3))assert.ok(counted.red.some(line=>line.includes(dir)));
  assert.deepEqual(counted.removable,[]);held.release();
});

test('release checks exact holder identity, is idempotent and preserves another holder',t=>{
  const f=fixture(t),first=f.acquire(),second=f.acquire(),dir=join(f.root,f.bundle,'holders');
  assert.equal(readdirSync(dir).length,2);first.release();first.release();assert.equal(readdirSync(dir).length,1);
  const path=join(dir,readdirSync(dir)[0]!),original=readFileSync(path,'utf8');
  writeFileSync(path,original.replace('"version": 1','"version": 2'));
  assert.throws(()=>second.release(),/future holder version/);
  writeFileSync(path,original);second.release();assert.deepEqual(readdirSync(dir),[]);
});

test('staging detects a changed compiler before publishing paths or a lease',t=>{
  const f=fixture(t);writeFileSync(f.source,'different compiler');
  assert.throws(()=>f.acquire(),/compiler changed while staging/);
  assert.deepEqual(readdirSync(f.root),[]);
});

test('complete bundle identity separates suite-only changes and reuses identical immutable members',t=>{
  const f=fixture(t),suite=join(f.cache,'suite');writeFileSync(suite,'suite one');
  const acquire=(reverse=false)=>pinBinaries({root:f.root,hash:f.hash,run:join(f.cache,'run'),
    binaries:reverse?{'nts-suite':suite,nts:f.source}:{nts:f.source,'nts-suite':suite},now:()=>0,wallNow:()=>100_000});
  const first=acquire(),oldSuite=first.paths['nts-suite']!,before=statSync(oldSuite);
  const pairs=Object.entries(first.members).sort(([a],[b])=>a<b?-1:a>b?1:0);
  assert.equal(first.bundleSha256,createHash('sha256').update(JSON.stringify(pairs)).digest('hex'));
  const same=acquire(true);assert.equal(same.bundleSha256,first.bundleSha256);assert.deepEqual(same.paths,first.paths);
  assert.equal(statSync(oldSuite).ino,before.ino);assert.equal(statSync(oldSuite).mtimeMs,before.mtimeMs);
  writeFileSync(suite,'suite two');const changed=acquire();
  assert.notEqual(changed.bundleSha256,first.bundleSha256);assert.notEqual(changed.paths.nts,first.paths.nts);
  assert.equal(changed.members.nts,first.members.nts,'compiler provenance remains its actual digest');
  assert.equal(readFileSync(oldSuite,'utf8'),'suite one');assert.equal(readFileSync(changed.paths['nts-suite']!,'utf8'),'suite two');
  same.release();changed.release();first.release();
});

test('reuse checks every member digest and never repairs or overwrites a mismatching executable',t=>{
  const f=fixture(t),first=f.acquire(),path=first.paths.nts!;
  chmodSync(path,0o755);writeFileSync(path,'corrupted pin');chmodSync(path,0o555);
  const dir=join(f.root,first.bundleSha256);f.age(dir,1000);const before=statSync(path);
  assert.throws(()=>f.acquire(),/pinned bundle member digest mismatch/);
  assert.throws(()=>f.acquire(),/pinned bundle member digest mismatch/);
  assert.equal(statSync(dir).mtimeMs,1000,'failed reuse never refreshes recency');
  assert.equal(JSON.parse(readFileSync(join(dir,'.corrupt-v1.json'),'utf8')).version,1);
  assert.ok(binaryPinDiagnostics(f.root).warnings.some(line=>line.includes(dir)&&line.includes('corrupt binary bundle')));
  assert.ok(counted(f).red.some(line=>line.includes(dir)&&line.includes('corrupt binary bundle')));
  assert.equal(readFileSync(path,'utf8'),'corrupted pin');assert.equal(statSync(path).ino,before.ino);
  assert.equal(readdirSync(join(f.root,first.bundleSha256,'holders')).length,1,'failed reuse releases only its own holder');
  first.release();
});

test('future corruption diagnostics are never overwritten by a failed reuse',t=>{
  const f=fixture(t),first=f.acquire(),path=first.paths.nts!,marker=join(f.root,first.bundleSha256,'.corrupt-v1.json');
  chmodSync(path,0o755);writeFileSync(path,'corrupted');chmodSync(path,0o555);
  writeFileSync(marker,'{"version":2}');
  assert.throws(()=>f.acquire(),/future corruption diagnostic version/);
  assert.equal(readFileSync(marker,'utf8'),'{"version":2}');
  assert.ok(binaryPinDiagnostics(f.root).warnings.some(line=>line.includes('future corruption diagnostic version')));
  first.release();
});

test('malformed and future corruption diagnostics also protect old unheld folders from pruning',t=>{
  const f=fixture(t),dirs=f.seed(13);
  for(const [i,bytes]of ['{"version":2}','malformed'].entries()){
    writeFileSync(join(dirs[i]!,'.corrupt-v1.json'),bytes);f.age(dirs[i]!,i*1000);
  }
  const held=f.acquire();
  for(const dir of dirs.slice(0,2))assert.equal(existsSync(dir),true);
  assert.equal(existsSync(dirs[2]!),false,'known ordinary unheld state still prunes');
  const report=binaryPinDiagnostics(f.root);
  for(const dir of dirs.slice(0,2))assert.ok(report.warnings.some(line=>line.includes(dir)));
  held.release();
});

const PAUSED_PIN_CHILD=generatedJavaScript(`const {pinBinaries}=await import(process.argv[1]);
pinBinaries({root:process.argv[2],hash:process.argv[3],run:process.argv[4],binaries:{nts:process.argv[5]},now:()=>0,wallNow:()=>100000});`);

for(const point of ['created','copied'] as const)test('a publisher killed after staging is '+point+' leaves a safely reclaimable owner',async t=>{
  const f=fixture(t),copy=join(f.cache,'stage');copyModuleClosure(['tooling/gate/binary-pins.ts'],copy);
  const file=join(copy,'tooling/gate/binary-pins.ts'),source=readFileSync(file,'utf8');
  const anchor=point==='created'?'let published=false,stageOwned=true;':'const stagedLease=join(staging,\'holders\',row.token+\'.json\');durableRecord(stagedLease,row);';
  assert.equal(source.split(anchor).length,2);
  const barrier=generatedJavaScript("process.stdout.write('staged:'+staging+'\\n');__pauseRead(0,Buffer.alloc(1),0,1,null);");
  writeFileSync(file,"import {readSync as __pauseRead} from 'node:fs';\n"+source.replace(anchor,anchor+'\n'+barrier));
  const env=fixtureEnvironment(t),unit='nts-907-pin-killed-'+randomUUID();
  const {child,ended,stopped}=startTestUnit(['--wait','--pipe','--collect','--unit='+unit,...toolingSliceArgs(env,'agent'),
    '-p','CPUWeight=20','-p','LimitCORE=0','-p','KillSignal=SIGKILL',
    ...Object.entries(env).filter((pair):pair is [string,string]=>typeof pair[1]==='string').map(([name,value])=>'--setenv='+name+'='+value),
    '--','taskset','-c','0-3,6-31',process.execPath,'--input-type=module','-e',PAUSED_PIN_CHILD,
    pathToFileURL(file).href,f.root,f.hash,join(f.cache,'run'),f.source],{env,stdin:'pipe'});
  let output='';
  child.stdout.on('data',part=>output+=String(part));
  try{
    await waitFor('publisher staged its owned directory',()=>output.includes('staged:'),{stopped});
    const path=output.split('\n').find(line=>line.startsWith('staged:'))!.slice('staged:'.length);
    assert.equal(existsSync(path),true);
    const held=f.acquire();assert.ok(binaryPinDiagnostics(f.root).notices.some(line=>line.includes(path)&&line.includes('live staging')));
    const stoppedUnit=testUserManager('systemctl', ['stop',unit], { env });assert.equal(stoppedUnit.status,0,stoppedUnit.stderr);
    const result=await ended;assert.notEqual(result.status,0,result.stderr);assert.equal(existsSync(path),true,'SIGKILL bypassed finally');
    const later=f.acquire();assert.equal(existsSync(path),false,'the next locked prune reclaimed the exact dead owner');
    later.release();held.release();
  }finally{child.stdin!.end();testUserManager('systemctl', ['stop',unit], { env });await ended;}
});

const PIN_CHILD=generatedJavaScript(`import {readSync,readFileSync} from 'node:fs';
import {createHash} from 'node:crypto';
const {pinBinaries}=await import(process.argv[1]);
process.stdout.write('ready\\n');readSync(0,Buffer.alloc(1),0,1,null);
const source=process.argv[3],hash=createHash('sha256').update(readFileSync(source)).digest('hex');
const held=pinBinaries({root:process.argv[2],hash,run:process.argv[4],binaries:{nts:source},now:()=>0,wallNow:()=>100000});
process.stdout.write('held:'+JSON.stringify(held.paths)+'\\n');readSync(0,Buffer.alloc(1),0,1,null);
held.release();`);

test('24 simultaneous starts publish complete leases and serialize release and retention',async t=>{
  const f=fixture(t),stage=join(f.cache,'stage');copyModuleClosure(['tooling/gate/binary-pins.ts'],stage);
  const entry=pathToFileURL(join(stage,'tooling/gate/binary-pins.ts')).href;
  const children=Array.from({length:24},(_,i)=>{
    const source=join(f.cache,'compiler-'+i);writeFileSync(source,'compiler '+i);
    return lockChild(t,PIN_CHILD,[entry,f.root,source,join(f.cache,'run-'+i)]);
  });
  await Promise.all(children.map(child=>child.wait('ready')));
  for(const child of children)child.child.stdin.write('g');
  await Promise.all(children.map(child=>child.wait('held:')));
  const dirs=readdirSync(f.root).filter(name=>/^[0-9a-f]{64}$/.test(name));assert.equal(dirs.length,24);
  for(const dir of dirs){assert.equal(readdirSync(join(f.root,dir,'holders')).length,1);assert.ok(readFileSync(join(f.root,dir,'nts')).length);}
  for(const child of children)child.child.stdin.end();
  assert.deepEqual(await Promise.all(children.map(child=>child.closed)),Array(24).fill(0));
  assert.equal(readdirSync(f.root).filter(name=>/^[0-9a-f]{64}$/.test(name)).length,10);
  assert.deepEqual(binaryPinDiagnostics(f.root),{warnings:[],notices:[]});
});
