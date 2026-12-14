import assert from 'node:assert/strict';
import {dirname,join,resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {dependencyCapability,type DependencyRepository} from '../differential/oracle-dependencies.ts';
import {nodeResolutionDirectory,type NodeResolutionRun} from '../differential/oracle-runtime.ts';
import {fixtureDependencyCache} from '../inputs/dependency-inputs.ts';
import {gateEnvironment} from './canonical-environment.ts';
import {declaredOracleToolchain,ownedCacheEnvironment,ownTemporary,childTemporary} from './host-environment.ts';
import {HOST_OBSERVATIONS,hostObservations,type HostObservationFixture} from './host-observations.ts';
import {assertRunTemporary,assertRunTemporaryOpen,captureRunTemporary,FAILED_TEMP_MAX_BYTES} from './run-temporary.ts';
import {suppliedHost} from './reject-live-test-effects.ts';

export const source='/virtual/nts/source',home='/virtual/nts/home',oracle=join(source,'node_modules/typescript');
const actualSource=resolve(fileURLToPath(new URL('../..',import.meta.url)));
const bucket=()=>({some:{avg10:0,totalUsec:0},full:{avg10:0,totalUsec:0}});
const pressure={identity:'fixture',resources:{cpu:bucket(),memory:bucket(),io:bucket()}};
const packet:HostObservationFixture={
  version:1,memory:{file:'/virtual/meminfo'},paging:{file:'/virtual/vmstat'},disk:{freeBytes:2**40,freeInodes:2**30},
  load:[0,0,0],width:{logical:8,available:8},cpu:{kind:'fixed',default:{usageUsec:0,userUsec:0,systemUsec:0}},
  selfCpu:{kind:'fixed',value:{userUsec:0,systemUsec:0}},allocated:{kind:'fixed',defaultBytes:0},
  resident:{kind:'fixed',defaultBytes:0},scopePeak:{kind:'fixed',bytes:0,resettable:true},clock:{kind:'fixed',now:0},
  wallClock:{kind:'fixed',now:0},loopDelay:{kind:'fixed',value:{count:0,maxMs:null,p99Ms:null}},
  pressure:{kind:'fixed',ownGroup:'/fixture',machine:pressure,default:pressure},
  processUsers:{kind:'proc',root:'/virtual/proc'},unitUsers:{kind:'fixed',units:[]},
};

export function environmentFixture(){
  type Entry={kind:'file'|'link'|'directory';ino:number;mode:number;bytes?:string};
  let id=1;
  const run=join(home,'.cache/run'),base={PATH:'/fixture/bin',HOME:join(run,'home'),JAVA_HOME:'/jdk with spaces',CARGO_HOME:'/cargo',RUSTUP_HOME:'/rustup'};
  const files=new Map<string,Entry>();
  function put(path:string,kind:Entry['kind'],bytes?:string,mode=0o700){
    files.set(path,{kind,ino:id++,mode,bytes});
  }
  function mkdir(path:string,recursive=true,mode=0o700):void{
    if(files.has(path))return;
    const parent=dirname(path);
    if(parent!==path&&!files.has(parent)){assert.ok(recursive,path);mkdir(parent,true,mode);}
    put(path,'directory',undefined,mode);
  }
  const write=(path:string,bytes:string)=>{mkdir(dirname(path));put(path,'file',bytes,0o644);};
  mkdir(run);
  mkdir(join(base.HOME,'.cache'));
  write(join(source,'package.json'),JSON.stringify({devDependencies:{typescript:'7'}}));
  write(join(oracle,'package.json'),'{}');
  write(join(source,'pnpm-lock.yaml'),'lock');
  const absent=(path:string):never=>{throw Error('fixture path is missing: '+path);};
  const unexpected=():never=>{throw Error('unexpected repository observation');};
  const read=(path:string)=>files.get(path)?.bytes??absent(path);
  const realpath=(path:string)=>path===actualSource?source:files.has(path)?path:absent(path);
  const stat=(path:string)=>{
    const entry=files.get(path)??absent(path);
    return {isDirectory:()=>entry.kind==='directory',isSymbolicLink:()=>entry.kind==='link',
      uid:1000,dev:1,ino:entry.ino,mode:entry.mode};
  };
  const exists=(path:unknown)=>typeof path==='string'&&files.has(path);
  const storage={home:()=>home,uid:()=>1000,exists,read,realpath,stat,mkdir,token:()=>String(id++),
    mkdtemp(prefix:string){const path=prefix+id;mkdir(path);return path;},
    capture:(path:string,previous?:Parameters<typeof captureRunTemporary>[1],owner=home)=>captureRunTemporary(path,previous,owner,storage),
    assert:(temporary:Parameters<typeof assertRunTemporary>[0],owner:string)=>assertRunTemporary(temporary,owner,storage),
  };
  const repo:DependencyRepository={
    canonical:realpath,head:()=>'a'.repeat(40),read:(root,path)=>Buffer.from(read(join(root,path))),
    recipe:()=>['package.json'],exists:(root,path)=>exists(join(root,path)),
    tracked:unexpected,dirty:unexpected,tree:unexpected,show:unexpected,manager:unexpected,select:unexpected,
  };
  const dependency:typeof dependencyCapability=(root,directory,admission,owner,env,temporary)=>
    dependencyCapability(root,directory,admission,owner,env??{},temporary,repo,()=> 'fixed helper');
  const processIdentity={pid:42,birth:'101'};
  const resolution={alive:(candidate:Pick<NodeResolutionRun,'pid'|'birth'>)=>candidate.pid===processIdentity.pid&&candidate.birth===processIdentity.birth,
    uid:storage.uid,stat};
  const resolutionDirectory=(owner:NodeResolutionRun|undefined)=>nodeResolutionDirectory(owner,'26.13.0',resolution);
  let observationPacket:Partial<HostObservationFixture>=structuredClone(packet);
  const io:NonNullable<Parameters<typeof gateEnvironment>[2]>={
    home:storage.home,node:()=>'/fixture/node',linux:()=>true,realpath,exists,
    chooseJdk:()=>undefined,toolchainDirectories:()=>['/fixture'],
    declaredOracleToolchain:root=>declaredOracleToolchain(root,{exists,read,realpath}),
    hostObservations:env=>env?.[HOST_OBSERVATIONS]===undefined?suppliedHost({}):hostObservations(env,path=>{
      assert.equal(path,'/virtual/observations');return JSON.stringify(observationPacket);
    }),
    assertRunTemporaryOpen:(path,owner)=>assertRunTemporaryOpen(path,owner,storage),
    pruneRunTemporaries:()=>({removed:[],protected:[],retained_bytes:0,free_bytes:null,minimum_free_bytes:null,max_bytes:FAILED_TEMP_MAX_BYTES}),
    captureRunTemporary:storage.capture,
    ownedCacheEnvironment:(env,options)=>ownedCacheEnvironment(env,options,storage),
    assertSealedOracleRun:unexpected,dependencyCapability:dependency,nodeResolutionDirectory:resolutionDirectory,
    resolutionOwner(path){mkdir(path);const {dev,ino,uid}=stat(path);return {...processIdentity,root:{path,dev,ino,uid}};},
  };
  return {run,base,home,source,oracle,dependency,processIdentity,observationPath:'/virtual/observations',
    dependencyCache:fixtureDependencyCache(source,realpath),
    plan:(env:NodeJS.ProcessEnv,options:Parameters<typeof gateEnvironment>[1])=>gateEnvironment(env,options,io),
    cache:(env:NodeJS.ProcessEnv,path:string)=>ownedCacheEnvironment(env,{temporary:path},storage),
    own:(path:string,env:NodeJS.ProcessEnv)=>ownTemporary(path,env,storage),
    child:(env:NodeJS.ProcessEnv,path:string,prefix:string)=>childTemporary(env,path,prefix,storage),
    invalidateProcessUsers(){const {processUsers:removed,...invalid}=observationPacket;observationPacket=invalid;},
    exists,write,read,stat,mkdir,put,replaceDirectory:(path:string)=>put(path,'directory'),resolutionDirectory,
  };
}
