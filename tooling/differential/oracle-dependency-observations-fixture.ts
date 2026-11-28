import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {join,relative} from 'node:path';
import {captureDependencies,dependencyCapability,sealDependencyCapability,type DependencyCapability,type DependencyCaptureIO,type DependencyRepository} from './oracle-dependencies.ts';
import {assertSealedOracleRun,dependencySealReady} from './oracle-seal/main.ts';
import {observed,requiredObservation} from './oracle-test-observations.ts';
import type {HostObservations} from '../gate/host-observations.ts';
import {identity} from '../inputs/dependency-inputs.ts';
import type {DependencyEntry} from '../inputs/dependency-inventory.ts';

export const digest=(bytes:string|Buffer)=>createHash('sha256').update(bytes).digest('hex');
export const ROOT='/repo';
export const RUN='/run';
export const PACKAGE='packages/one/package.json';
export const COMMAND='packages/one/command.js';
export const VALUE='packages/one/value.ts';
export const UNREAD='packages/one/unread.ts';
export const PRODUCER='tooling/inputs/dependency-inventory.ts';
export const NODE={version:'26.13.0',platform:'linux',arch:'x64'};
const PIN={spec:'pnpm@10.0.0',declared:'pnpm@10.0.0',version:'10.0.0',sha512:'pin'};
export const LOCK='lockfile bytes';
export const FILES={
  'package.json':'{"private":true,"packageManager":"pnpm@10.0.0"}',
  'pnpm-lock.yaml':LOCK,
  'pnpm-workspace.yaml':'packages: [packages/*]',
  [PACKAGE]:'{"name":"owned-one","version":"1.0.0","bin":{"owned":"./command.js"}}',
  [COMMAND]:'#!/usr/bin/env node\nconsole.log(1);\n',
  [VALUE]:'export const value=19;',
  [UNREAD]:'export const unread=73;',
  [PRODUCER]:'inventory recipe',
  'docs/outside.md':'outside input control',
};
type Source={head:string;work:Map<string,string>;revisions:Map<string,ReadonlyMap<string,string>>};
type StoredFile={bytes:Buffer;ino:bigint;mode:bigint;mtime:bigint;ctime:bigint};
export function canonical(cap:DependencyCapability):NodeJS.ProcessEnv{
  const raw=JSON.stringify(cap);
  const owned={NTS_ORACLE_DEPENDENCIES:raw};
  return {NTS_ORACLE_DEPENDENCIES:raw,NTS_GATE_ENV_CONTEXT:JSON.stringify({owned,report:{version:1,host:owned},resolutionOwner:{pid:73}})};
}

export function dependencyObservations(){
  const sources=new Map<string,Source>(),stored=new Map<string,StoredFile>(),directories=new Set<string>();
  const images=new Map<string,DependencyEntry[]>();
  const waits=new Set<string>(),leases=new Set<string>(),locks=new Set<string>();
  const report:string[]=[],builds:string[]=[];
  const node={...NODE};
  let serial=0n,tick=0,exit=0,wait=false;
  const now=()=>++tick;
  const host=observed<HostObservations>('host',{now});
  const source=(path:string)=>requiredObservation('repository',sources,path);
  const commit=(root=ROOT)=>{
    const tree=source(root);
    tree.head=String(++serial).padStart(40,'0');tree.revisions.set(tree.head,new Map(tree.work));
  };
  const addSource=(root:string,files:Iterable<readonly [string,string]>)=>{
    sources.set(root,{head:'',revisions:new Map(),work:new Map(files)});commit(root);
  };
  addSource(ROOT,Object.entries(FILES));
  const revision=(root:string,name:string)=>requiredObservation('revision',source(root).revisions,name==='HEAD'?source(root).head:name);
  const repository=observed<DependencyRepository>('repository adapter',{
    canonical:path=>{source(path);return path;},
    head:path=>source(path).head,
    read:(root,path)=>Buffer.from(requiredObservation('working bytes',source(root).work,path)),
    exists:(root,path)=>source(root).work.has(path),
    recipe:()=>[PRODUCER],
    tracked:root=>[...revision(root,'HEAD').keys()].sort(),
    dirty:(root,paths)=>paths.some(path=>source(root).work.get(path)!==revision(root,'HEAD').get(path)),
    tree:(root,rev,paths)=>[...revision(root,rev)]
      .filter(([path])=>!paths||paths.some(spec=>path===spec||path.startsWith(spec+'/')))
      .sort(([a],[b])=>Buffer.compare(Buffer.from(a),Buffer.from(b)))
      .map(([path,bytes])=>`100644 blob ${digest(bytes).slice(0,40)}\t${path}`),
    show:(root,rev,path)=>requiredObservation('committed bytes',revision(root,rev),path),
    manager:()=>PIN,
    async select(cap,paths,onCommand){
      const root=cap.source,files=revision(root,cap.sourceRevision);
      assert.ok(paths.includes(PACKAGE),'workspace metadata reached the package manager');
      const commands=new Map([
        [JSON.stringify(['--version']),PIN.version],
        [JSON.stringify(['--recursive','--include-workspace-root','list','--depth=-1','--json']),JSON.stringify([{path:root},{path:join(root,'packages/one')}])],
      ]);
      return identity(root,{pin:PIN,run:async args=>{
        onCommand();return requiredObservation('package-manager command',commands,JSON.stringify(args));
      }},{
        read:file=>Buffer.from(requiredObservation('installer bytes',files,relative(root,file))),
        regularFile:file=>files.has(relative(root,file))||undefined,
        realpath:file=>{
          if(file!==root&&file!==join(root,'packages/one'))throw Error('missing importer realpath observation: '+file);
          return file;
        },
        runtime:{node:node.version,platform:node.platform,arch:node.arch},
      });
    },
  });
  const file=(path:string)=>requiredObservation('image bytes',stored,path);
  const read=(path:string)=>file(path).bytes;
  const write=(path:string,text:Buffer|string)=>{
    const old=stored.get(path),at=++serial;
    stored.set(path,{bytes:Buffer.from(text),ino:old?.ino??at,mode:old?.mode??0o644n,mtime:at,ctime:at});
  };
  const chmod=(path:string,mode:number)=>{const entry=file(path);entry.mode=BigInt(mode);entry.ctime=++serial;};
  const inspect=(path:string)=>{
    const entry=file(path);
    return {file:true,dev:1n,ino:entry.ino,uid:1000n,mode:0o100000n|entry.mode,nlink:1n,size:BigInt(entry.bytes.length),mtimeNs:entry.mtime,ctimeNs:entry.ctime};
  };
  const helper=()=>digest('fixture provisioner');
  const io=observed<DependencyCaptureIO>('dependency capture',{
    repository,helper,node,
    host:()=>host,
    seal:{inspect,now,append:(path,text)=>write(path,(stored.get(path)?.bytes.toString()??'')+text)},
    wallNow:()=>1000+tick,
    read,exists:path=>stored.has(path)||directories.has(path),
    mkdir:path=>{directories.add(path);},
    publish(path,value){assert.ok(!stored.has(path),'new publication: '+path);write(path,JSON.stringify(value,null,2)+'\n');},
    write,chmod,inventory:path=>requiredObservation('image inventory',images,path),
    packageMetadata(path){throw Error('missing package metadata observation: '+path);},
    admission(cap){
      return async ({signal})=>{
        if(wait){
          waits.add(cap.directory);
          try{await new Promise<never>((_resolve,reject)=>{
            signal?.throwIfAborted();
            if(!signal)throw Error('missing cancellation signal');
            signal.addEventListener('abort',()=>reject(signal.reason),{once:true});
          });}finally{waits.delete(cap.directory);}
        }
        leases.add(cap.directory);
        return {
          snapshot:{context:cap.admission.kind,freeBytes:64*2**30,diskFloorBytes:40*2**30,mount:'/run',reservedBytes:2**30,admitted:true},
          lease:{id:'receipt',pid:73,identity:'process-73',path:cap.directory,bytes:2**30,release:()=>{assert.ok(leases.delete(cap.directory));}},
        };
      };
    },
    lock(path){
      if(locks.has(path))return null;
      locks.add(path);return {close:()=>{assert.ok(locks.delete(path));}};
    },
    async build(cap,inputSha256,_env,_signal,accept){
      assert.equal(digest(read(join(cap.directory,'install-inputs.json'))),inputSha256);
      builds.push(cap.source);
      const tree=join(cap.directory,'tree');
      const entries:DependencyEntry[]=[{path:'node_modules',kind:'directory',mode:0o555}];
      const files=revision(cap.source,cap.sourceRevision);
      for(const path of [COMMAND]){
        const bytes=requiredObservation('installed command bytes',files,path);
        write(join(tree,path),bytes);entries.push({path,kind:'file',mode:0o555,bytes:Buffer.byteLength(bytes),sha256:digest(bytes)});
      }
      if(exit===0){
        directories.add(join(tree,'node_modules'));images.set(tree,entries);
        write(join(cap.directory,'build-result.json'),JSON.stringify({entries,allocatedBytes:4096}));
      }
      const result={run:{status:exit,signal:null,out:exit===0?'':'frozen install refused',stdout:'',stderr:'',elapsedMs:1},
        args:['run-own-producer'],scope:'/fixture',peakBytes:4096,cpu:{usage_usec:13,user_usec:10,system_usec:3},oom:0};
      accept(result);return result;
    },
    report:text=>{report.push(text);},
  });
  const cap=(name:string,root=ROOT,temporary?:DependencyCapability['temporary'])=>
    dependencyCapability(root,join(RUN,name,'tmp','dependencies'),{kind:'standalone'},null,{},temporary,repository,helper);
  const cold=(cap:DependencyCapability,signal?:AbortSignal,env=canonical(cap))=>captureDependencies(cap,signal,env,io);
  const seal=(cap:DependencyCapability)=>sealDependencyCapability(cap,canonical(cap),undefined,io);
  const calls=(cap:DependencyCapability)=>(stored.get(join(cap.directory,'oracle-dependency-calls.jsonl'))?.bytes.toString().trim()??'')
    .split('\n').filter(Boolean).map(line=>JSON.parse(line));
  return {io,cap,cold,seal,calls,builds,report,required:read,write,chmod,file,inspect,stored,images,directories,
    waits,leases,locks,source,addSource,commit,fail:()=>{exit=1;},block:()=>{wait=true;},
    change:(path:string,text:string,root=ROOT)=>source(root).work.set(path,text),
    delete:(path:string)=>source(ROOT).work.delete(path),
    json:(path:string)=>JSON.parse(read(path).toString('utf8')),
    acquire:(cap:DependencyCapability)=>dependencySealReady(cap,canonical(cap),io.node.version,io.seal),
    assertSealed:(cap:DependencyCapability,env=canonical(cap))=>assertSealedOracleRun(env,'linux',io.node.version,io.seal),
  };
}

