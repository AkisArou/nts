// Native TypeScript comes from the gate's pinned installation.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {readSync,writeSync} from 'node:fs';
import {createRequire} from 'node:module';
import {dirname,join} from 'node:path';
import {API,type BuildOrchestrator,type BuildOrchestratorOptions} from 'typescript/sync';

const typescript=requirePinnedTypeScript();
function requirePinnedTypeScript():string{
  const require=createRequire(import.meta.resolve('typescript/package.json'));
  const platform=require.resolve(`@typescript/typescript-${process.platform}-${process.arch}/package.json`);
  return join(dirname(platform),'lib',process.platform==='win32'?'tsc.exe':'tsc');
}
const startCompiler=spawn,readPipe=readSync,writePipe=writeSync;

/** The pinned build API speaks over its own stdio pipes. Project I/O stays in its host. */
export function virtualCompilerEffects(){
  let readFd:number|undefined,writeFd:number|undefined;
  const fd=(stream:unknown)=>(stream as {_handle?:{fd:number}}|null)?._handle?.fd;
  return {
    spawn:new Proxy(startCompiler,{apply(start,receiver,args){
      assert.equal(args[0],typescript,'only the pinned in-memory build API may start a process');
      const child:ReturnType<typeof spawn>=Reflect.apply(start,receiver,args);
      readFd=fd(child.stdout);writeFd=fd(child.stdin);
      return child;
    }}),
    filesystem:{
      readSync:new Proxy(readPipe,{apply(read,receiver,args){
        assert.equal(args[0],readFd,'the builder must read from its own RPC pipe');
        return Reflect.apply(read,receiver,args);
      }}),
      writeSync:new Proxy(writePipe,{apply(write,receiver,args){
        assert.equal(args[0],writeFd,'the builder must write to its own RPC pipe');
        return Reflect.apply(write,receiver,args);
      }}),
    },
  };
}

/** Use the pinned native builder. All project reads and emitted writes go to
 * this map, including config traversal and project-reference incremental state. */
export function buildVirtualProject(files:Map<string,string>,workspace:{root:string;project:string}){
  const root=workspace.root;
  const entries=(directory:string)=>{
    const filesHere=new Set<string>(),directories=new Set<string>(),prefix=directory+'/';
    for(const path of files.keys()){
      if(!path.startsWith(prefix))continue;
      const [first,...rest]=path.slice(prefix.length).split('/');
      (rest.length?directories:filesHere).add(first!);
    }
    return {files:[...filesHere],directories:[...directories],symlinks:undefined};
  };
  using api=new API({tsserverPath:typescript,useCaseSensitiveFileNames:true,fs:{
    directoryExists:path=>entries(path).files.length+entries(path).directories.length>0,
    getAccessibleEntries:entries,fileExists:path=>files.has(path),readFile:path=>files.get(path),
    realpath:path=>path,
    stat:path=>{
      const file=files.get(path);
      if(file!==undefined)return {mode:0o100644,size:Buffer.byteLength(file),mtime:new Date(1)};
      const children=entries(path);
      return children.files.length||children.directories.length?{mode:0o40755,size:0,mtime:new Date(1)}:undefined;
    },
    writeFile(path,bytes){assert.ok(path.startsWith(root+'/'),path);files.set(path,bytes);},
    removeFile(path){assert.ok(path.startsWith(root+'/'),path);files.delete(path);},
  }});
  // The pinned SDK ships this method but omits it from the API class's
  // declaration. Its exported build orchestrator types still describe it.
  const builds=api as API&{createBuildOrchestrator(projects:readonly string[],options:BuildOrchestratorOptions):BuildOrchestrator};
  using builder=builds.createBuildOrchestrator([workspace.project],{cwd:dirname(workspace.project),force:true});
  const result=builder.build();
  return {status:result.status,diagnostics:(result.diagnostics??[]).map(diagnostic=>JSON.stringify(diagnostic).replaceAll(root,'<root>'))};
}
