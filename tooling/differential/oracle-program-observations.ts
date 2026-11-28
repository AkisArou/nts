import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {writeFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import {dirname,join,sep} from 'node:path';
import type {Program,RawCompilerOptions} from 'typescript/sync';
import {oracleToolchainLocation} from '../gate/host-environment.ts';
import {emitOptions} from './oracle-emit.ts';
import {runAsCommand} from './command-entry/main.ts';
import {verifyToolchain} from './oracle-services.ts';

const ENTRY='main.ts';
const SOURCE=`import data from './data.json' with {type:'json'};
export const value=data.value;await Promise.resolve();void import('./other.js');
class Base { declare item:number; }
Object.defineProperty(Base.prototype,'item',{configurable:true,set(value:number){console.log(value);}});
class Derived extends Base { item=7; } export const field=new Derived();
`;
const TARGETS=[undefined,'ES5',...Array.from({length:12},(_,index)=>'ES'+(2015+index)),'ESNext'];
const recordFile=new URL('./oracle-program-observations.json',import.meta.url);

/** Capture the native API's Program and emit answers under stable names.
 * Current toolchain libraries remain the SDK's own inputs. */
export function observePinnedPrograms(){
  const {root,compiler,identity}=verifyToolchain(oracleToolchainLocation());
  const require=createRequire(join(root,'package.json'));
  const {API}=require('typescript/sync') as typeof import('typescript/sync');
  const {serverFS}=require('typescript/fs') as typeof import('typescript/fs');
  const area='/oracle-program-observations',entry=join(area,ENTRY),config=join(area,'tsconfig.json');
  const files=new Map([[entry,SOURCE],[join(area,'data.json'),'{"value":19}'],[join(area,'other.ts'),'export const value=23;']]);
  const local=(path:string)=>path===area||path.startsWith(area+sep);
  const api=new API({cwd:area,tsserverPath:compiler,fs:{
    readFile:path=>local(path)?files.get(path):serverFS.useOS,
    fileExists:path=>local(path)?files.has(path):serverFS.useOS,
    directoryExists:path=>local(path)?path===area:serverFS.useOS,
    getAccessibleEntries:path=>local(path)?{files:path===area?[...files.keys()].map(path=>path.slice(area.length+1)):[],directories:[],symlinks:undefined}:serverFS.useOS,
    realpath:path=>local(path)?path:serverFS.useOS,
    stat:serverFS.fakeStat,writeFile:serverFS.error,removeFile:serverFS.error,
  }});
  const hash=(value:unknown)=>createHash('sha256').update(JSON.stringify(value,(_key,item:unknown)=>
    typeof item==='string'?item.replaceAll(dirname(compiler),'<compiler>'):item)).digest('hex');
  const diagnostics=(program:Program)=>[
    program.getConfigFileParsingDiagnostics(),program.getProgramDiagnostics(),program.getGlobalDiagnostics(),
    program.getSyntacticDiagnostics(),program.getSemanticDiagnostics(),program.getDeclarationDiagnostics(),
  ];
  const observe=(program:Program)=>({
    files:hash(program.getSourceFileNames()),
    diagnostics:hash(diagnostics(program)),
    output:hash([...program.getJavaScriptEmit([entry]).outputFiles]),
  });
  try{
    return {version:1,typescript:identity.version,defaults:TARGETS.map(target=>{
      files.set(config,JSON.stringify({compilerOptions:{...(target?{target}:{}),strict:true,noEmit:true,types:[]},files:[ENTRY,'other.ts']}));
      const parsed=api.parseConfigFile(config),snapshot=api.createSnapshot({openProjects:[config]});
      try{
        assert.deepEqual(parsed.errors,[]);
        const configured=snapshot.getConfiguredProject(config);
        assert.ok(configured,'missing configured Program: '+String(target));
        const implicit=configured.program;
        if(target==='ES5')return {target,removed:implicit.getProgramDiagnostics().map(diagnostic=>diagnostic.code)};
        const carried=emitOptions('',parsed.options);
        const options={...parsed.options,module:carried.module,useDefineForClassFields:carried.useDefineForClassFields};
        const explicit=snapshot.update({createPrograms:[{rootFiles:parsed.fileNames,compilerOptions:options as RawCompilerOptions}]});
        try{
          const input=parsed.options.target===undefined?{}:{target:parsed.options.target};
          return {target:target??null,input,carried:{module:carried.module,useDefineForClassFields:carried.useDefineForClassFields},
            implicit:observe(implicit),explicit:observe(explicit.operation.createdPrograms[0]!)};
        }finally{explicit.dispose();}
      }finally{snapshot.dispose();api.clearSourceFileCache();}
    })};
  }finally{api.close();}
}

runAsCommand(import.meta.url,()=>{
  if(process.argv.length!==3||process.argv[2]!=='--record')throw Error('usage: oracle-program-observations.ts --record');
  writeFileSync(recordFile,JSON.stringify(observePinnedPrograms(),null,2)+'\n');
});
