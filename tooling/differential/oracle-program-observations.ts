import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {writeFileSync} from 'node:fs';
import {createRequire} from 'node:module';
import {dirname,isAbsolute,join,relative,sep} from 'node:path';
import type {Program,RawCompilerOptions} from 'typescript/sync';
import {oracleToolchainLocation} from '../gate/host-environment.ts';
import {emitOptions} from './oracle-emit.ts';
import {runAsCommand} from './command-entry/main.ts';
import {verifyToolchain} from './oracle-services.ts';
import {ORACLE_PROGRAM_SAMPLES,type OracleProgramSample} from './oracle-program-case-inputs.ts';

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
  const ast=require('typescript/ast') as typeof import('typescript/ast');
  const {API}=require('typescript/sync') as typeof import('typescript/sync');
  const {serverFS}=require('typescript/fs') as typeof import('typescript/fs');
  const area='/oracle-program-observations',entry=join(area,ENTRY),config=join(area,'tsconfig.json');
  const files=new Map([[entry,SOURCE],[join(area,'data.json'),'{"value":19}'],[join(area,'other.ts'),'export const value=23;']]);
  const local=(path:string)=>path===area||path.startsWith(area+sep);
  const directories=()=>new Set([area,...[...files.keys()].map(file=>dirname(file))]);
  const api=new API({cwd:area,tsserverPath:compiler,fs:{
    readFile:path=>local(path)?files.get(path):serverFS.useOS,
    fileExists:path=>local(path)?files.has(path):serverFS.useOS,
    directoryExists:path=>local(path)?directories().has(path):serverFS.useOS,
    getAccessibleEntries:path=>local(path)?{
      files:[...files.keys()].filter(file=>dirname(file)===path).map(file=>relative(path,file)),
      directories:[...directories()].filter(file=>file!==path&&dirname(file)===path).map(file=>relative(path,file)),symlinks:undefined,
    }:serverFS.useOS,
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
    const defaults=TARGETS.map(target=>{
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
    });
    const samples=Object.fromEntries(Object.entries<OracleProgramSample>(ORACLE_PROGRAM_SAMPLES).map(([name,sample])=>{
      files.clear();
      for(const [file,text] of Object.entries(sample.files))files.set(join(area,file),text);
      files.set(config,JSON.stringify({compilerOptions:{strict:true,target:'ES2026',types:[],rootDir:'.',rewriteRelativeImportExtensions:true,...sample.options},files:sample.roots}));
      const parsed=api.parseConfigFile(config),outputRoot=join(area,'output');
      assert.deepEqual(parsed.errors,[],name+' parsed options');
      const checking=api.createProgram(parsed.fileNames,parsed.options as RawCompilerOptions);
      const program=api.createProgram(parsed.fileNames,{...parsed.options,...emitOptions(outputRoot,parsed.options)} as RawCompilerOptions);
      try{
        const checkingDiagnostics=diagnostics(checking).flat();
        const {target,module,moduleResolution}=parsed.options;
        const {sourceMap,useDefineForClassFields}=parsed.options;
        const options={target,module,moduleResolution,...(sourceMap===undefined?{}:{sourceMap}),
          ...(useDefineForClassFields===undefined?{}:{useDefineForClassFields})};
        if(sample.expectedDiagnostic!==undefined){
          const codes=checkingDiagnostics.map(diagnostic=>diagnostic.code);
          assert.ok(codes.includes(sample.expectedDiagnostic),name+' did not report its expected diagnostic');
          return [name,{options,outputs:[],diagnostics:codes}];
        }
        assert.deepEqual(checkingDiagnostics,[],name+' diagnostics');
        const imports=Object.fromEntries(sample.roots.map(file=>{
          const source=checking.getSourceFile(join(area,file));
          assert.ok(source,name+' missing Program source '+file);
          return [file,source.imports.flatMap(literal=>{
            if(!ast.isStringLiteralLikeNode(literal))throw Error('missing Program import text: '+file);
            const target=checking.getResolvedModuleFromModuleSpecifier(literal)?.resolvedFileName;
            return [{text:literal.text,...(target&&local(target)?{target:relative(area,target)}:{})}];
          })];
        }));
        const output=program.getJavaScriptEmit(parsed.fileNames);
        assert.equal(output.emitSkipped,false,name);
        assert.deepEqual(output.diagnostics,[],name);
        const files=[...output.outputFiles].map(([file,value])=>{
          const part=relative(outputRoot,file);
          assert.ok(part!=='..'&&!part.startsWith('..'+sep)&&!isAbsolute(part),file);
          const lease=api.createSourceFile(file,value.text);
          try{
            const imports=lease.sourceFile.imports.flatMap(literal=>'text' in literal&&typeof literal.text==='string'?[literal.text]:[]);
            const source=value.sourceFileName?relative(area,value.sourceFileName):undefined;
            return {file:part,text:value.text,imports,...(source?{source}:{})};
          }finally{lease.dispose();}
        });
        return [name,{options,outputs:files,imports,diagnostics:[]}];
      }finally{program.dispose();checking.dispose();api.clearSourceFileCache();}
    }));
    return {version:1,typescript:identity.version,defaults,samples};
  }finally{api.close();}
}

runAsCommand(import.meta.url,()=>{
  if(process.argv.length!==3||process.argv[2]!=='--record')throw Error('usage: oracle-program-observations.ts --record');
  writeFileSync(recordFile,JSON.stringify(observePinnedPrograms(),null,2)+'\n');
});
