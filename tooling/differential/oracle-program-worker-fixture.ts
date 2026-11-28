import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import type {Dirent,Stats} from 'node:fs';
import {basename,dirname,join,relative,resolve,sep} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import type {API} from 'typescript/sync';
import {emitOptions,finishOracleSnapshot,OracleWorker,type EmitOptions,type OracleExecutionIO,type OracleOptions,type OraclePrepared,type OracleWorkerIO,type ProgramEmission} from './oracle-emit.ts';
import {OracleFilesystem,parseOraclePackageMetadata,type OracleFilesystemQueries} from './oracle-filesystem.ts';
import {ORACLE_RUNTIME_FILES} from './oracle-runtime.ts';
import {observed,observedOracleIdentity,requiredObservation} from './oracle-test-observations.ts';

const hash=(value:string|Buffer)=>createHash('sha256').update(value).digest('hex');

type Node={kind:'directory'}|{kind:'file';bytes:Buffer}|{kind:'symlink';target:string};
function programFiles(){
  const nodes=new Map<string,Node>([['/',{kind:'directory'}]]);
  const path=(name:string)=>{assert.ok(name.startsWith('/'),name);return resolve(name);};
  const mkdir=(name:string)=>{
    name=path(name);
    const node=nodes.get(name);
    if(node?.kind==='directory')return;
    if(node)throw Error('observed directory occupied: '+name);
    mkdir(dirname(name));nodes.set(name,{kind:'directory'});
  };
  const write=(name:string,value:string|Buffer)=>{
    name=path(name);
    mkdir(dirname(name));nodes.set(name,{kind:'file',bytes:Buffer.from(value)});
  };
  const resolvePath=(name:string)=>{
    name=path(name);
    for(let count=0;count<64;count++){
      const parts=name.split('/').slice(1);
      let changed=false,at='/';
      for(const [index,part] of parts.entries()){
        at=join(at,part);
        const node=nodes.get(at);
        if(node?.kind==='symlink'){
          name=resolve(dirname(at),node.target,...parts.slice(index+1));changed=true;break;
        }
      }
      if(!changed)return name;
    }
    throw Error('observed symbolic link cycle: '+name);
  };
  const bytes=(name:string)=>{
    const node=nodes.get(resolvePath(name));
    return node?.kind==='file'?node.bytes:null;
  };
  const read=(name:string)=>{
    const value=bytes(name);
    if(value===null)throw Error('missing worker byte observation: '+name);
    return value;
  };
  const kind=(name:string)=>nodes.get(path(name))?.kind??null;
  const linkText=(name:string)=>{
    const node=nodes.get(path(name));return node?.kind==='symlink'?node.target:null;
  };
  const link=(target:string,name:string)=>{
    mkdir(dirname(name));nodes.set(path(name),{kind:'symlink',target});
  };
  const stat=(name:string,follow=false):Stats|null=>{
    const node=nodes.get(follow?resolvePath(name):path(name));
    if(!node)return null;
    const size=node.kind==='file'?node.bytes.length:0;
    return observed<Stats>('file metadata',{
      blocks:1,size,mtime:new Date(0),mode:node.kind==='directory'?0o40755:0o100644,
      isFile:()=>node.kind==='file',isDirectory:()=>node.kind==='directory',isSymbolicLink:()=>node.kind==='symlink',
    });
  };
  const names=(name:string)=>[...nodes.keys()].filter(child=>child!==name&&dirname(child)===name).map(child=>basename(child)).sort();
  const tree=(name:string)=>[...nodes.keys()].filter(child=>child.startsWith(name+sep));
  const directory=(name:string)=>names(name).map(child=>{
    const item=kind(join(name,child));
    return observed<Dirent>('directory entry',{
      name:child,parentPath:name,isDirectory:()=>item==='directory',isFile:()=>item==='file',isSymbolicLink:()=>item==='symlink',
    });
  });
  const entries=(name:string)=>tree(name).filter(path=>kind(path)!=='directory').sort();
  const remove=(name:string)=>{for(const item of [name,...tree(name)])nodes.delete(item);};
  const rename=(from:string,to:string)=>{
    const source=requiredObservation('rename source',nodes,from);
    nodes.delete(from);nodes.set(to,source);
  };
  const directoryEntries=(name:string)=>{
    const children=names(resolvePath(name));
    return {files:children.filter(child=>stat(join(name,child),true)?.isFile()),directories:children.filter(child=>stat(join(name,child),true)?.isDirectory())};
  };
  return {nodes,mkdir,write,read,bytes,kind,stat,link,linkText,resolvePath,names,directory,directoryEntries,entries,remove,rename,
    exists:(name:string)=>nodes.has(resolvePath(name)),
  };
}

type Output={file:string;text:string;source?:string;imports?:string[]};
type ProjectObservation={
  roots:string[];
  options?:EmitOptions;
  inputs?:string[];
  outputs:Output[];
  imports?:Record<string,{text:string;target?:string;runtime?:boolean}[]>;
  diagnostics?:string;
  probes?:string[];
};

const syntaxKey=(text:string)=>text.replace(/\n?\/\/# sourceMappingURL=[^\r\n]+(?:\r?\n)?$/,'').trimEnd();

export function programWorkerFixture(source:Record<string,string>,observedProjects:Record<string,ProjectObservation>){
  const root='/project',workerDir='/worker',toolchain='/typescript';
  const data=programFiles(),commands:string[]=[],cache='/owner-cache',mount=join(cache,'toolchain');
  const projects=new Map(Object.entries(observedProjects).map(([name,value])=>[join(root,name),value]));
  const projectConfig=(file:string)=>requiredObservation('configured Program',projects,file);
  const moduleLookups=new Map<string,readonly string[]>([['{}',[]]]);
  for(const [name,text] of Object.entries(source)){
    data.write(join(root,name),text);moduleLookups.set(syntaxKey(text),[]);
  }
  for(const [config,record] of projects){
    if(!data.exists(config))data.write(config,'{}');
    for(const output of record.outputs)moduleLookups.set(syntaxKey(output.text),output.imports??(record.imports?.[output.source??'']??[]).map(item=>item.text));
    for(const [file,imports] of Object.entries(record.imports??{})){
      const bytes=data.bytes(join(root,file));
      if(bytes)moduleLookups.set(syntaxKey(bytes.toString('utf8')),imports.map(item=>item.text));
    }
  }
  for(const file of ORACLE_RUNTIME_FILES)data.write(fileURLToPath(new URL(file,import.meta.url)),'observed runtime asset '+file);
  data.write(fileURLToPath(new URL('./oracle-toolchain.json',import.meta.url)),JSON.stringify({execution:{args:[]}}));
  const storedSnapshots=new Map<string,Parameters<OracleWorkerIO['publishSnapshot']>[2]>();
  const descriptors=new Map<string,{version:1;identity:OraclePrepared['identity'];runtimeAssets:Record<string,string>|undefined}>();
  const options=(file:string):EmitOptions=>({
    configFilePath:file as EmitOptions['configFilePath'],target:13,module:7,rootDir:root as EmitOptions['rootDir'],...projectConfig(file).options,
  });
  type Parsed=ReturnType<API['parseConfigFile']>;
  const parsed=(file:Parameters<API['parseConfigFile']>[0]):Parsed=>{
    if(typeof file!=='string')throw Error('missing Program URI observation: '+file.uri);
    const fileNames=projectConfig(file).roots.map(name=>join(root,name) as Parsed['fileNames'][number]);
    return {fileNames,options:options(file),errors:[],projectReferences:[]};
  };
  const noGenerator={*gen(){throw Error('missing a TypeScript API generator observation');}};
  const api=observed<API>('TypeScript API',{
    parseConfigFile:Object.assign(parsed,noGenerator),
    clearSourceFileCache:Object.assign(()=>{},noGenerator),
    close:Object.assign(()=>{},noGenerator),
    createSourceFile:((_file:string,text:string)=>({
      sourceFile:{imports:requiredObservation('TypeScript syntax',moduleLookups,syntaxKey(text)).map(text=>({text}))},dispose(){},
    })) as unknown as API['createSourceFile'],
  });
  let serial=0,clock=0;
  const now=()=>++clock;
  const fsQueries=observed<OracleFilesystemQueries>('source filesystem',{
    bytes:data.bytes,metadata:path=>data.stat(path,true),directoryEntries:data.directoryEntries,
    physicalPath:data.resolvePath,linkText:data.linkText,runtimeEntries:data.names,runtimeKind:data.kind,now,
  });
  const run:OracleWorkerIO['run']=async(executable,args,cwd)=>{
    assert.equal(executable,'/observed/node');assert.equal(args[1],'--emit-program');
    const bytes=data.read(args[2]!);assert.equal(hash(bytes),args[3]);
    const request=JSON.parse(bytes.toString('utf8')) as {project:string;output:string};
    assert.equal(cwd,dirname(request.project));
    commands.push(request.project);
    const input=projectConfig(request.project),status=input.diagnostics?2:0;
    const inventory=(input.inputs??input.roots).map(name=>({path:join(root,name),declaration:/\.d\.[cm]?ts$/.test(name),external:false,defaultLibrary:false}));
    const observations:{kind:'file';path:string;value:string|null}[]=inventory.map(fact=>({kind:'file' as const,path:fact.path,value:hash(data.read(fact.path))}));
    const hashes=Object.fromEntries(inventory.map(fact=>[fact.path,hash(data.read(fact.path))]));
    for(const name of input.probes??[]){
      const path=join(root,name),bytes=data.bytes(path);
      observations.push({kind:'file',path,value:bytes?hash(bytes):null});
    }
    const edges=inventory.map(fact=>({file:fact.path,imports:(input.imports?.[relative(root,fact.path)]??[]).map((item,i)=>({
      text:item.text,pos:i,end:i+item.text.length,runtime:item.runtime,resolved:item.target?{resolvedFileName:join(root,item.target)}:null,
    }))}));
    const out:ProgramEmission={
      version:1,requestSha256:args[3]!,project:request.project,options:{...options(request.project),...emitOptions(request.output,options(request.project))},
      observations,inventory,outputs:input.outputs.map(item=>({path:join(request.output,item.file),text:item.text,...(item.source?{sourceFileName:join(root,item.source)}:{})})),
      inputHashes:{checking:hashes,emission:hashes},checkerImports:[],deferredImports:[],placementOverlays:[],emitSkipped:!!status,
      diagnostics:input.diagnostics??'',proof:{beforeFiles:inventory.map(row=>row.path),afterFiles:inventory.map(row=>row.path),
        beforeEdges:edges,afterEdges:edges,beforeDiagnostics:{semantic:[]},afterDiagnostics:{semantic:[]},emitDiagnostics:[]},
    };
    return {status,stdout:JSON.stringify(out)+'\n',stderr:''};
  };
  const io=observed<OracleWorkerIO>('worker',{
    filesystem:()=>new OracleFilesystem(undefined,fsQueries),
    open(directory){
      data.mkdir(directory);
      return {binding:{
        root:toolchain,compiler:'/typescript/tsc',identity:observedOracleIdentity.typescript,
        files:new Map(),nativeFiles:new Map(),nativePackage:'typescript-native',nativeRoot:toolchain,executable:'tsc',
      },identity:observedOracleIdentity,compiler:'/typescript/tsc',ownerCache:cache,privateCache:false,snapshot:mount,toolchainInputs:new Map(),
      api,runtimeSyntax:observed<typeof import('typescript/ast')>('TypeScript syntax operations',{})};
    },
    sealReady:()=>'/sealed-dependencies/ready.json',
    environment:()=>({NTS_ORACLE_DEPENDENCIES:JSON.stringify({source:'/dependency-owner',directory:'/sealed-dependencies'})}),
    files:observed<OracleWorkerIO['files']>('worker files',{
      read:data.read,write:data.write,exists:data.exists,mkdir:data.mkdir,privateDirectory:prefix=>{
        const path=prefix+ ++serial;data.mkdir(path);return path;
      },
      realpath:data.resolvePath,link:data.link,stat:path=>{
        const info=data.stat(path);if(!info)throw Error('missing worker stat observation: '+path);return info;
      },directory:data.directory,rename:data.rename,entries:data.entries,protect(){},remove:data.remove,
      packageMetadata:path=>parseOraclePackageMetadata(data.read(join(path,'package.json')).toString('utf8')),
    }),
    nodeVersion:'26.13.0',platform:'linux',executable:'/observed/node',now,cpu:()=>({user:0,system:0}),
    ownerScope:()=>undefined,
    async publishSnapshot(directory,record,index){
      storedSnapshots.set(directory,index);
      descriptors.set(directory,{version:1,identity:record.identity,runtimeAssets:record.runtimeAssets});
      return {path:'runtime-index/'+ '1'.repeat(64)+'.json',sha256:'1'.repeat(64)};
    },
    run,
  });
  const worker=new OracleWorker(workerDir,toolchain,[],73,io);
  const request=(entry='src/main.ts',directory='/emit',other:Partial<OracleOptions>={}):OracleOptions=>({entry:join(root,entry),directory,...other});
  const json=(path:string)=>JSON.parse(data.read(path).toString('utf8'));
  const finish=(prepared:OraclePrepared)=>{
    const filesystem=new OracleFilesystem(undefined,fsQueries);
    return finishOracleSnapshot(prepared,observed<OracleExecutionIO>('snapshot finalization',{
      read:data.read,index:directory=>({get:key=>key==='descriptor'?requiredObservation('snapshot descriptor',descriptors,directory):undefined}),
      observe:filesystem.observe,now,
    }));
  };
  const published=(prepared:OraclePrepared,source:string)=>{
    const manifest=json(prepared.manifest);
    const output=manifest.sources[join(root,source)];
    assert.equal(typeof output,'string','missing published source: '+source);
    return join(dirname(prepared.manifest),output);
  };
  return {root,worker,io,data,run,commands,request,json,storedSnapshots,observeSyntax:(text:string,imports:string[])=>{moduleLookups.set(syntaxKey(text),imports);},path:(name:string)=>join(root,name),
    url:(name:string)=>pathToFileURL(join(root,name)).href,finish,published};
}
