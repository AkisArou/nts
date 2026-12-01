import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {mkdirSync,readFileSync,symlinkSync,writeFileSync} from 'node:fs';
import {dirname,join} from 'node:path';
import {test,type TestContext} from 'node:test';
import {cargoCompileTargets,cargoMetadata} from './cargo-inputs.ts';
import {cargoSync} from './cargo.ts';
import {checkCargoWatches} from './cargo-watch-parity.ts';
import {gitArguments} from './git-arguments/main.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {ownMemoryEnv} from './test-memory.ts';
import {testScratch} from './test-scratch.ts';
import {runTestProfile,TEST_PROFILE_MANIFEST} from './test-profile.ts';

function workspace(t:TestContext){
  const root=testScratch(t,'cargo-watch-parity'),env=ownMemoryEnv(join(root,'machine'),fixtureEnvironment(t));
  const write=(path:string,text:string)=>{
    const file=join(root,path);mkdirSync(dirname(file),{recursive:true});writeFileSync(file,text);
  };
  const git=(...args:string[])=>execFileSync('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});
  const profile=readFileSync(TEST_PROFILE_MANIFEST,'utf8').split(/(?=^\[)/m).find(part=>part.startsWith('[profile.nts-dev]'))!;
  write('Cargo.toml','[workspace]\nresolver="2"\nmembers=["left","right","default-watch"]\nexclude=["windows"]\n'+profile);
  const pkg=(name:string,extra='')=>{
    write(name+'/Cargo.toml','[package]\nname="'+name+'"\nversion="0.0.0"\nedition="2024"\n'+extra);
    write(name+'/src/lib.rs','pub fn present() {}');
  };
  const mark=`use std::{io::Write, path::PathBuf};
fn main() {
    let path = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("executions");
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    log.write_all(b"x").unwrap();`;
  write('shared.rs','const _: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/compile.txt"));\n'+
    mark+'\n    println!("cargo:rerun-if-env-changed=NTS_SUITE_LAYOUT");\n}\n');
  write('left/compile.txt','left compile input');
  write('right/compile.txt','right compile input');
  write('default-watch/build.rs',mark+'\n}\n');
  write('windows/build.rs','fn main() {}\n');
  write('left/fixture.txt','initial env-only package file');
  write('default-watch/fixture.txt','initial default-watch package file');
  const left='build="../shared.rs"\n[target.\'cfg(windows)\'.dependencies]\nwindows={path="../windows"}\n';
  pkg('left',left);pkg('right','build="../shared.rs"\n');pkg('default-watch');pkg('windows');
  git('init','--quiet','--initial-branch=main');
  const stage=()=>{
    const lock=cargoSync(['generate-lockfile','--offline'],{cwd:root,env,encoding:'utf8'});
    assert.equal(lock.status,0,lock.stderr);
    git('add','Cargo.toml','Cargo.lock','left','right','default-watch','windows','shared.rs');
  };
  return {root,env,write,pkg,left,stage};
}

test('Cargo parity follows host build units, shared script owners and environment-only watches',async t=>{
  const f=workspace(t);
  f.write('left/src/lib.rs','#[path="fixture.md"] mod fixture;');
  f.write('left/src/fixture.md','include!("alias.inc");');
  f.write('left/src/logical.txt','logical Rust source directory');
  f.write('right/endpoint.inc','pub const EMBED: &str = r#include_str!("logical.txt");');
  symlinkSync('../../right/endpoint.inc',join(f.root,'left/src/alias.inc'));
  f.stage();
  const {builds}=cargoCompileTargets(cargoMetadata(f.root),f.root);
  assert.deepEqual(builds.map(build=>[build.directory,build.source]).sort(),[
    ['default-watch','default-watch/build.rs'],['left','shared.rs'],['right','shared.rs'],['windows','windows/build.rs'],
  ]);
  assert.notEqual(builds.find(build=>build.directory==='left')?.packageId,builds.find(build=>build.directory==='right')?.packageId);
  const artifacts=join(f.root,'artifacts.json'),target=join(f.root,'target');
  const run=async (layout:string)=>{
    const status=await runTestProfile('workspace',['--no-run','--locked','--offline'],
      {...f.env,CARGO_TARGET_DIR:target,CARGO_BUILD_JOBS:'1',CARGO_INCREMENTAL:undefined,NTS_TEST_PROFILE:undefined,NTS_SUITE_LAYOUT:layout},f.root,{artifacts});
    assert.equal(status,0);
    const receipt=JSON.parse(readFileSync(artifacts,'utf8')) as Parameters<typeof checkCargoWatches>[1];
    const parity=checkCargoWatches(f.root,receipt);
    assert.deepEqual(parity.problems,[]);
    assert.equal(parity.builders,process.platform==='win32'?4:3);
    assert.equal(parity.watches,2);
    return ['left','right','default-watch'].map(directory=>{
      const owner=builds.find(build=>build.directory===directory)!;
      const script=receipt.buildScripts.find(script=>script.package_id===owner.packageId)!;
      return readFileSync(join(script.out_dir,'executions'),'utf8');
    });
  };
  assert.deepEqual(await run('original'),['x','x','x']);
  const readReceipt=()=>JSON.parse(readFileSync(artifacts,'utf8')) as Parameters<typeof checkCargoWatches>[1];
  const ownerId=(directory:string)=>builds.find(build=>build.directory===directory)!.packageId;
  const builder=(receipt:ReturnType<typeof readReceipt>,directory:string)=>receipt.artifacts.find(artifact=>
    artifact.package_id===ownerId(directory)&&artifact.target.kind.includes('custom-build'))!;
  const swapped=readReceipt(),left=builder(swapped,'left'),right=builder(swapped,'right');
  [left.filenames,right.filenames]=[right.filenames,left.filenames];
  const mismatches=checkCargoWatches(f.root,swapped).problems;
  for(const directory of ['left','right']){
    assert.ok(mismatches.includes('shared.rs build-script dep-info emitted but not decoded: '+directory+'/compile.txt'));
    assert.ok(mismatches.includes('shared.rs build-script dep-info decoded but not emitted: '+directory+'/compile.txt'));
  }
  const wrongTarget=readReceipt();
  builder(wrongTarget,'left').target.name='unexpected-script-target';
  assert.throws(()=>checkCargoWatches(f.root,wrongTarget),/unknown build-script artifact.*left.*shared\.rs/);
  f.write('left/fixture.txt','edited env-only package file');
  f.write('default-watch/fixture.txt','edited default-watch package file');
  assert.deepEqual(await run('original'),['x','x','xx']);
  assert.deepEqual(await run('changed'),['xx','xx','xx']);
});

test('a manifest adding a local build-dependency names its script and helper',t=>{
  const f=workspace(t);
  f.pkg('left',f.left+'[build-dependencies]\nhelper={package="right",path="../right"}\n');
  f.stage();
  assert.throws(()=>cargoCompileTargets(cargoMetadata(f.root),f.root),
    /shared\.rs has an unsupported repository-local build-dependency: right \(right\)/);
});
