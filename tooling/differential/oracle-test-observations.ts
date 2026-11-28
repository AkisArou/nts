import {createHash} from 'node:crypto';
import {dirname,join,resolve,sep} from 'node:path';
import {pathToFileURL} from 'node:url';
import {acceptOracleProgram,emitOptions,emitProgram,type EmitOptions,type OracleExecutionIO,type OracleIdentity,type OracleOwnerCacheIO,type OraclePrepared,type OracleRuntimeNode,type ProgramEmission} from './oracle-emit.ts';
import {OracleFilesystem,type OracleFilesystemQueries} from './oracle-filesystem.ts';
import {capturedModuleIdentity,oracleModuleHooks,OracleResolutionDomain,ORACLE_NODE_RESOLUTION_RECIPE,oracleRuntimeQueryFacts,validateRuntimeObservations,type HostObservation,type ObservationKind,type OracleHookInputs} from './oracle-runtime.ts';

/** Supply only observed operations. Unexpected access fails at its owner. */
export function observed<T extends object>(owner:string,answers:Partial<T>):T{
  return new Proxy(answers,{
    get(target,key,receiver){
      if(!Object.hasOwn(target,key))throw Error(`missing ${owner} observation: ${String(key)}`);
      return Reflect.get(target,key,receiver);
    },
  }) as T;
}

export function requiredObservation<Key,Value>(owner:string,answers:ReadonlyMap<Key,Value>,key:Key):Value{
  if(!answers.has(key))throw Error(`missing ${owner} observation: ${String(key)}`);
  return answers.get(key)!;
}
const hash='0'.repeat(64);
export const observedOracleIdentity:OracleIdentity={
  version:1,toolchainCaptureSha256:hash,publisherSha256:hash,runtimeModulesSha256:hash,childBootstrapSha256:hash,
  executionSha256:hash,assetsSha256:hash,resolutionSha256:hash,filesystemSha256:hash,runtimeSha256:hash,
  emitterSha256:hash,loaderSha256:hash,toolchainRecordSha256:hash,options:'observed',
  typescript:{version:'observed',rootPackageSha256:hash,packageSha256:hash,nativeSha256:hash,nativePackageSha256:hash},
};

/** A retained stream follows its object when a new pathname replaces it. */
export function executionObservations(){
  const files=new Map<string,{text:string}>(),streams=new Set<{text:string}>();
  const manifest='/oracle/manifest.json',loaderState='unused';
  const prepared:OraclePrepared={
    manifest,loaderState,args:[],identity:observedOracleIdentity,
    env:{NTS_ORACLE_EMIT_MANIFEST:manifest,NTS_ORACLE_EMIT_STATUS:loaderState,NTS_ORACLE_TYPESCRIPT:'/oracle/typescript'},
    snapshot:{version:1,manifestSha256:hash,index:{path:join('runtime-index',hash+'.json'),sha256:hash}},
  };
  let serial=0;
  const create=(path:string,text:string)=>{
    if(files.has(path))throw Error('duplicate execution observation: '+path);
    const file={text};files.set(path,file);return file;
  };
  const io=observed<OracleExecutionIO>('execution I/O',{
    mkdir(){},
    privateDirectory:prefix=>prefix+ ++serial,
    writeNew:create,
    openEvents(path){
      const file=create(path,'');streams.add(file);
      return {read(){
        if(!streams.has(file))throw Error('event stream closed: '+path);
        return file.text;
      },close(){
        if(!streams.delete(file))throw Error('event stream already closed: '+path);
      }};
    },
  });
  return {
    prepared,io,count:()=>streams.size,
    text:(path:string)=>requiredObservation('execution file',files,path).text,
    write(path:string,text:string){
      const file=files.get(path);
      if(file)file.text=text;else create(path,text);
    },
    append(path:string,text:string){requiredObservation('event stream',files,path).text+=text;},
    rename(source:string,target:string){
      files.set(target,requiredObservation('event stream',files,source));files.delete(source);
    },
  };
}

/** The child resolver runs against a captured graph and explicit current
 * answers. Its next hook is provided by each test. */
export function hookObservations(){
  const root='/session/tree/application',nodes=new Map<string,OracleRuntimeNode>();
  const capturedBytes=new Map<string,Buffer>(),current=new Map<string,OracleRuntimeNode>();
  const currentBytes=new Map<string,Buffer>();
  const roots=[root+'/app'],events:string[]=[],extensions=['.js','.json','.node'];
  const entries=new Map<string,unknown>();
  const put=(path:string,node:OracleRuntimeNode)=>{
    nodes.set(path,node);current.set(path,{...node});
  };
  const dir=(path:string)=>{
    if(path!==root&&path.startsWith(root+sep)&&!nodes.has(dirname(path)))dir(dirname(path));
    put(path,{kind:'directory'});
  };
  const hash=(bytes:Buffer)=>createHash('sha256').update(bytes).digest('hex');
  const file=(path:string,text:string,facts:Partial<OracleRuntimeNode>={})=>{
    dir(dirname(path));
    const bytes=Buffer.from(text);capturedBytes.set(path,bytes);currentBytes.set(path,bytes);
    put(path,{kind:'file',sha256:hash(bytes),...facts});
  };
  const packageFile=(directory:string,main:string|null=null)=>{
    file(join(directory,'package.json'),JSON.stringify({type:'module',main}),{package:{valid:true,main,name:null,exports:null}});
  };
  dir(root);dir(root+'/app');packageFile(root+'/app');
  const identity=capturedModuleIdentity(path=>{
    const node=nodes.get(path);
    return node?.kind==='symlink'?resolve(dirname(path),node.link!):undefined;
  });
  const tree={root,identity},trees=new Map([[root,tree]]),treeFor=(file:string)=>file.startsWith(root+sep)?tree:undefined;
  const runtimeKinds={get:(path:string)=>nodes.get(path)?.kind};
  const runtimeLinks={get:(path:string)=>nodes.get(path)?.link};
  const runtimeHashes={get:(path:string)=>nodes.get(path)?.sha256};
  const domains=()=>new OracleResolutionDomain({
    recipe:ORACLE_NODE_RESOLUTION_RECIPE,roots,excluded:[],
    aliases:path=>{
      const node=nodes.get(path);return node?.kind==='symlink'?resolve(dirname(path),node.link!):undefined;
    },
    lookup:path=>nodes.get(path),
  });
  let time=0,live=0;
  const routes=new Map<string,NonNullable<ReturnType<OracleHookInputs['compiled']>>>();
  const sources=new Map<string,NonNullable<ReturnType<OracleHookInputs['sources']['get']>>>();
  const assets=new Map<string,string>();
  const liveBytes=(path:string)=>requiredObservation('runtime bytes',currentBytes,path);
  const io:OracleHookInputs={
    descriptor:{entry:'/app/main.mjs'},index:entries,trees,treeFor,sources,executions:routes,outputOwners:routes,
    ownerImports:new Map(),assetsBySource:assets,runtimeHashes,bootstrapFiles:new Map(),bootstrapURL:'data:text/javascript,bootstrap',
    bootstrap:()=>undefined,plainParents:new Set(),plainLoads:new Set(),authoredInputs:new Set(),governedOriginals:new Map(),
    dependencyRoot:undefined,dependencySource:undefined,dependencyFiles:new Set(),executionDriver:undefined,
    compiled:file=>routes.get(file),
    publishedExecution:source=>requiredObservation('source routes',sources,source)[0]!.execution,
    domainProofs:{get:key=>{if(key!==root)throw Error('missing domain observation: '+key);const domain=domains();return domain.prove.bind(domain);}},
    runtimeQueryFacts:(_root,queries)=>oracleRuntimeQueryFacts({runtimeRoots:[root],identity,runtimeKinds,runtimeLinks,runtimeHashes},queries),
    replayRuntime(kind,path){
      const node=current.get(path);
      if(kind==='runtimeKind')return node?.kind??null;
      if(kind==='readlink')return node?.link??null;
      if(kind==='file')return hash(liveBytes(path));
      throw Error('missing runtime observation: '+kind+' '+path);
    },
    read:liveBytes,pathPresent:path=>current.has(path),now:()=>++time,
    extensionRegistry:()=>({keys:extensions,matches:extensions.length===3}),
    inputType:()=>false,builtin:name=>name.startsWith('node:'),nodeMajor:26,liveResolution:()=>{live++;},
    route:file=>join('/session',file),plainReceipt:()=>{throw Error('missing plain CommonJS receipt observation');},
    instrument(error){events.push(String(error));throw error;},
  };
  const hook=oracleModuleHooks(io);
  const context=(parent=root+'/app/main.mjs',conditions=['node','import'])=>({parentURL:pathToFileURL(parent).href,conditions,importAttributes:{}});
  return {root,roots,io,hook,context,dir,file,packageFile,put,domains,identity,nodes,current,currentBytes,capturedBytes,extensions,events,live:()=>live,routes,sources,assets,entries};
}

/** The producer announces the bytes it actually checked and emitted. The
 * consumer verifies them against its own source observation. */
export function programAcceptanceObservations(source='console.log(19);\n',declaration?:string){
  const root='/oracle/project',output='/oracle/owner/output';
  const entry=join(root,'src/main.ts'),project=join(root,'tsconfig.json'),types=join(root,'src/types.d.ts');
  const files=new Map([[entry,Buffer.from(source)]]);
  if(declaration!==undefined)files.set(types,Buffer.from(declaration));
  const hash=(bytes:Buffer)=>createHash('sha256').update(bytes).digest('hex');
  const observedBytes=Object.fromEntries([...files].map(([path,bytes])=>[path,hash(bytes)]));
  const requestSha256='1'.repeat(64);
  const options:EmitOptions={configFilePath:project as EmitOptions['configFilePath'],target:13,module:7,moduleResolution:3,noEmit:true};
  const preparedOptions={...options,...emitOptions(output,options)};
  const proof={
    beforeFiles:[...files.keys()],afterFiles:[...files.keys()],beforeEdges:[],afterEdges:[],
    beforeDiagnostics:{semantic:[]},afterDiagnostics:{semantic:[]},emitDiagnostics:[] as unknown[],
    beforeOptions:options,afterOptions:preparedOptions,
    changedOptions:Object.keys(preparedOptions).filter(key=>JSON.stringify(Reflect.get(options,key))!==JSON.stringify(Reflect.get(preparedOptions,key))),
  };
  const compile:ProgramEmission={
    version:1,requestSha256,project,options:preparedOptions,
    inventory:[...files.keys()].map(path=>({path,declaration:path===types,external:false,defaultLibrary:false})),
    observations:Object.entries(observedBytes).map(([path,value])=>({kind:'file',path,value})),
    outputs:[{path:join(output,'src/main.js'),sourceFileName:entry,text:source}],
    inputHashes:{checking:{...observedBytes},emission:{...observedBytes}},
    placementOverlays:[],checkerImports:[],deferredImports:[],emitSkipped:false,diagnostics:'',
    proof,
  };
  const reported:ProgramEmission[]=[];
  let qualityClock=0;
  const accept=(record=compile,status=0)=>{
    const filesystem=new OracleFilesystem(undefined,observed<OracleFilesystemQueries>('Program filesystem',{
      bytes:path=>requiredObservation('Program bytes',files,path),
      physicalPath:path=>path,
      now:()=>++qualityClock,
    }));
    return acceptOracleProgram({status,stdout:JSON.stringify(record),stderr:''},{
      requestSha256:()=>requestSha256,entry,project,output,filesystem,toolchainInputs:new Map(),
      recordResult:record=>{reported.push(record);},
    });
  };
  return {root,entry,project,types,compile,accept,reported,files,proof};
}

export function diagnostics(text:string,cwd:string){
    try{const record=JSON.parse(text);if(record?.version===1&&'emitSkipped' in record)text=record.diagnostics||record.instrument||text;}catch{}
    const result:unknown[]=[];
    for(const line of text.split(/\r?\n/)){
      const at=/^(.*?)\((\d+),(\d+)\): (error TS\d+:.*)$/.exec(line);
      if(at)result.push({file:resolve(cwd,at[1]!),line:Number(at[2]),column:Number(at[3]),message:at[4]});
      else if(/^error TS\d+:/.test(line)||/^\s+\S/.test(line))result.push(line);
    }
    return result;
}

export function ownerEmissionObservations(rows:HostObservation[],diagnostics=''){
  const files=new Map<string,Buffer>(),current=new Map<string,HostObservation>();
  const key=(kind:ObservationKind,path:string)=>JSON.stringify([kind,path]);
  for(const row of rows)current.set(key(row.kind,row.path),row);
  const template=programAcceptanceObservations().compile,records:ProgramEmission[]=[];
  const calls:Parameters<OracleOwnerCacheIO['report']>[0][]=[];
  const io:OracleOwnerCacheIO={
    nodeVersion:'26.13.0',
    read:file=>requiredObservation('owner cache bytes',files,file),
    exists:file=>files.has(file),
    lock:(_path,run)=>run(),
    validate:rows=>{validateRuntimeObservations(rows,(kind,path)=>requiredObservation('owner input',current,key(kind,path)).value,()=>0);},
    produce(file,sha256){
      const request=JSON.parse(io.read(file).toString('utf8'));
      const record={...structuredClone(template),requestSha256:sha256,project:request.project,
        options:{...template.options,outDir:request.output},diagnostics,emitSkipped:!!diagnostics,observations:structuredClone([...current.values()])};
      if(diagnostics)record.proof={beforeDiagnostics:{semantic:[]},afterDiagnostics:{semantic:[]}};
      records.push(record);return record;
    },
    writeImmutable(file,text){
      if(files.has(file))throw Error('owner record already exists: '+file);
      files.set(file,Buffer.from(text));
    },
    publish:(file,text)=>{files.set(file,Buffer.from(text));},
    remove:file=>{files.delete(file);},
    report:call=>{calls.push(call);},
  };
  const project='/project/tsconfig.json',cache='/owner-cache';
  const run=(output='/mirror/output',owner=cache)=>{
    const file='/program-request.json',data=Buffer.from(JSON.stringify({version:1,project,output,cache:owner,
      compiler:'/typescript/tsc',toolchain:'/typescript',identity:observedOracleIdentity}));
    const sha=createHash('sha256').update(data).digest('hex');
    files.set(file,data);
    return emitProgram(file,sha,io);
  };
  return {run,project,calls,records,files,change:(row:HostObservation)=>{current.set(key(row.kind,row.path),row);}};
}
