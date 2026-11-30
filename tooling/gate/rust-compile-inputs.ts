import {existsSync,readFileSync} from 'node:fs';
import {posix,resolve} from 'node:path';
import {rustTokens,type RustToken} from './rust-test-paths.ts';
import {rustModuleEdges,rustChildDirectory} from './rust-modules.ts';
import {binarySourceRoots,type SourceBinary} from './source-root-recipe.ts';
import {oracleRecipePaths} from './oracle-recipe-paths.ts';

const includes=new Set(['include','include_str','include_bytes']);
const sourceRoots='tooling/cli/source-roots.txt';
const oracleRecipe='tooling/differential/oracle-runtime.ts';

function rustString(token:RustToken|undefined):string|undefined{
  if(!token?.literal)return;
  const raw=/^r(#{0,255})"([\s\S]*)"\1$/.exec(token.text);
  if(raw)return raw[2];
  if(!token.text.startsWith('"'))return;
  try{return JSON.parse(token.text) as string;}catch{return;}
}

function macro(tokens:readonly RustToken[],index:number):readonly RustToken[]|undefined{
  return tokens[index+1]?.text==='!'?tokens[index+2]?.children:undefined;
}

function walk(tokens:readonly RustToken[],visit:(tokens:readonly RustToken[],index:number)=>void):void{
  for(let index=0;index<tokens.length;index++){
    visit(tokens,index);
    const children=tokens[index]?.children;
    if(children)walk(children,visit);
  }
}

function normalized(base:string,path:string,owner:string):string{
  const result=posix.join(base,path);
  if(!path||path.startsWith('/')||/[\\\x00-\x1f]/.test(path)||result==='..'||result.startsWith('../'))
    throw Error('Rust compile input escapes the repository: '+owner+': '+path);
  return result==='.'?'':result;
}

export type RustIncludes={paths:string[];generated:boolean};
/** Literal paths, concat of literals, and Cargo's two directory variables.
 * An unsupported macro operand names the source and line instead of losing
 * its dependency. Only an actual Cargo build may own an OUT_DIR include. */
export function rustIncludes(file:string,source:string,crate:string):RustIncludes{
  const paths=new Set<string>();
  let generated=false;
  walk(rustTokens(source),(tokens,index)=>{
    const name=tokens[index]!.text,args=macro(tokens,index);
    if(!includes.has(name)||!args)return;
    const failure=()=>Error('Rust compile input: unsupported '+name+'! path in '+file+':'+
      source.slice(0,tokens[index]!.start).split('\n').length);
    const literal=rustString(args[0]);
    if(literal!==undefined&&(args.length===1||args.length===2&&args[1]!.text===',')){
      paths.add(normalized(posix.dirname(file),literal,file));return;
    }
    const parts=args[0]?.text==='concat'?macro(args,0):undefined;
    if(!parts||args.length!==3&&!(args.length===4&&args[3]?.text===','))throw failure();
    let base=posix.dirname(file),suffix='',offset=0,outDir=false;
    const variable=parts[0]?.text==='env'?macro(parts,0):undefined;
    if(variable){
      const name=rustString(variable[0]);
      if(variable.length!==1||name!=='CARGO_MANIFEST_DIR'&&name!=='OUT_DIR')throw failure();
      base=crate;offset=4;
      if(parts[3]?.text!==',')throw failure();
      outDir=name==='OUT_DIR';
    }
    for(let at=offset;at<parts.length;at+=2){
      const part=rustString(parts[at]);
      if(part===undefined||at+1<parts.length&&parts[at+1]!.text!==',')throw failure();
      suffix+=part;
    }
    if(variable&&!suffix.startsWith('/'))throw failure();
    if(outDir){
      if(suffix.slice(1).split('/').some(part=>!part||part==='.'||part==='..')||suffix.includes('\\'))throw failure();
      generated=true;return;
    }
    paths.add(normalized(base,variable?suffix.slice(1):suffix,file));
  });
  return {paths:[...paths],generated};
}

type Read=(path:string)=>string;
function buildSourcePopulation(entry:string,crate:string,read:Read,exists:(path:string)=>boolean):Map<string,string>{
  const files=new Map<string,string>();
  const pending=[{path:entry,directory:posix.dirname(entry)}];
  while(pending.length){
    const {path,directory}=pending.pop()!;
    if(files.has(path))continue;
    const source=read(path);files.set(path,source);
    for(const included of rustIncludes(path,source,crate).paths.filter(name=>name.endsWith('.rs')))
      pending.push({path:included,directory:posix.dirname(included)});
    for(const edge of rustModuleEdges(path,source,directory)){
      const found=edge.candidates.filter(exists);
      if(found.length!==1)throw Error('Rust build input: ambiguous module '+path+': '+edge.name);
      pending.push({path:found[0]!,directory:rustChildDirectory(found[0]!,edge.explicitPath)});
    }
  }
  return files;
}

type Watch={literal:string[];computed:number};
function watchFormat(tokens:readonly RustToken[],index:number):string|undefined{
  if(tokens[index]?.text!=='println'&&tokens[index]?.text!=='print')return;
  const format=rustString(macro(tokens,index)?.[0]);
  return format===undefined?undefined:/^cargo::?rerun-if-changed=(.*)$/.exec(format)?.[1];
}

function rerunDirectives(sources:ReadonlyMap<string,string>,crate:string):Watch{
  const literal:string[]=[];let computed=0;
  for(const [path,source] of sources)walk(rustTokens(source),(tokens,index)=>{
    const watch=watchFormat(tokens,index);
    if(watch===undefined)return;
    if(macro(tokens,index)!.length===1&&!/[{}]/.test(watch))literal.push(normalized(crate,watch,path));
    else computed++;
  });
  return {literal,computed};
}

/** An unregistered script may take a branch that emits nothing. Only a
 * literal initial directive in main proves Cargo never uses its default. */
function startsWithWatch(source:string):boolean{
  const tokens=rustTokens(source);
  const start=tokens.findIndex((token,index)=>token.text==='fn'&&tokens[index+1]?.text==='main');
  const body=start<0?undefined:tokens[start+3]?.children;
  const watch=body&&watchFormat(body,0);
  return watch!==undefined&&!!body&&macro(body,0)?.length===1&&!/[{}]/.test(watch);
}

function oracleInputs(read:Read):string[]{
  return [oracleRecipe,...oracleRecipePaths(read(oracleRecipe),oracleRecipe).map(path=>posix.join('tooling/differential',path))];
}

function emittedRoots(binary:SourceBinary,read:Read):string[]{
  return [sourceRoots,...binarySourceRoots(binary,read(sourceRoots),read)];
}

type BuildRecipe={computed:number;paths:(read:Read)=>string[]};
// Computed watches are expanded from the source populations their builders
// already enumerate. Unknown computed directives fail before selection.
const recipes:Readonly<Record<string,BuildRecipe>>={
  'build/build.rs':{computed:3,paths:read=>{
    const recipe='build/node-deps/recipes.json',files=Object.keys((JSON.parse(read(recipe)) as {files:Record<string,string>}).files);
    return [recipe,'.tool-versions',...files.map(file=>normalized('third_party/node-source',file,recipe))];
  }},
  'compiler/frontend-ts/build.rs':{computed:2,paths:read=>{
    const source=read('compiler/frontend-ts/build_support.rs');
    const dirs=[...source.matchAll(/^\s*\("[^"]+", "(compiler\/[^"]+)"\),$/gm)].map(match=>match[1]!);
    if(!dirs.length)throw Error('Rust build input: compiler/frontend-ts/build_support.rs names no stamp crates');
    return ['Cargo.toml','Cargo.lock',...dirs];
  }},
  'compiler/frontend-tsrs/build.rs':{computed:3,paths:()=>[
    'compiler/frontend-tsrs/build.rs','compiler/frontend-tsrs/Cargo.toml','Cargo.lock','rust-toolchain.toml',
    'third_party/tsrs/UPSTREAM.json','third_party/tsrs/MANIFEST',
  ]},
  'compiler/unicode/build.rs':{computed:1,paths:read=>{
    const file='compiler/unicode/build.rs',source=read(file);
    const directory=/^const UCD_DIR: &str = "([^"]+)";$/m.exec(source)?.[1];
    const inputs=[...source.matchAll(/\bread_ucd\(\&root,\s*"([^"]+)"/g)].map(match=>match[1]!);
    if(!directory||!inputs.length)throw Error('Rust build input: unresolved Unicode inputs in '+file);
    return inputs.map(input=>normalized(posix.join('compiler/unicode',directory),input,file));
  }},
  'tooling/cli/build.rs':{computed:3,paths:read=>{
    const file='tooling/cli/src/generator_inputs.rs',source=read(file);
    const inputs=/GENERATORS:.*?=\s*&\[([\s\S]*?)\];/.exec(source)?.[1];
    if(!inputs)throw Error('Rust build input: unresolved generator inputs in '+file);
    const paths=[...inputs.matchAll(/"((?:\.\.\/|src\/)[^"]+)"/g)].map(match=>normalized('tooling/cli',match[1]!,file));
    if(!paths.length)throw Error('Rust build input: no generator inputs in '+file);
    return [...paths,...emittedRoots('nts',read)];
  }},
  'tooling/bench/build.rs':{computed:2,paths:read=>emittedRoots('nts-bench',read)},
  'tooling/deps/build.rs':{computed:1,paths:()=>['tooling/deps/Cargo.toml','tooling/deps/build.rs','Cargo.lock']},
  'tooling/differential/build.rs':{computed:1,paths:oracleInputs},
};

export function cargoBuildInputs(root:string,entry:string,crate:string):string[]{
  const read=(path:string)=>readFileSync(resolve(root,path),'utf8');
  const sources=buildSourcePopulation(entry,crate,read,path=>existsSync(resolve(root,path)));
  const {literal,computed}=rerunDirectives(sources,crate);
  const recipe=Object.hasOwn(recipes,entry)?recipes[entry]:undefined;
  if(computed!==(recipe?.computed??0))
    throw Error('Rust build input: unresolved computed cargo:rerun-if-changed in '+entry+
      ' (found '+computed+', declared '+(recipe?.computed??0)+')');
  // Cargo's default package scan applies when the script emits no path watch.
  const watches=recipe?[...literal,...recipe.paths(read)]
    :startsWithWatch(sources.get(entry)!)?literal:[crate,...literal];
  return [...new Set([...sources.keys(),...watches])];
}
