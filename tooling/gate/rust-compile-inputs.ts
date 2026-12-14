import {existsSync,readFileSync} from 'node:fs';
import {posix,resolve} from 'node:path';
import {rustTokens,type RustToken} from './rust-test-paths.ts';
import {rustModuleEdges,rustChildDirectory} from './rust-modules.ts';
import {binarySourceRoots,type SourceBinary} from './source-root-recipe.ts';
import {oracleRecipePaths} from './oracle-recipe-paths.ts';
import {repositoryInputPath,workingRepositoryEntries} from './repository-input-path.ts';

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
  const result=posix.join(base,path).replace(/\/+$/,'');
  if(!path||path.startsWith('/')||/[\\\x00-\x1f]/.test(path)||result==='..'||result.startsWith('../'))
    throw Error('Rust compile input escapes the repository: '+owner+': '+path);
  return result;
}

type IncludePath=(base:string,path:string,owner:string)=>string;
export type RustIncludes={paths:string[];sources:string[];generated:boolean};

/** Literal paths, concatenation and Cargo's directory variables. A local
 * literal-parameter macro is decoded at its call sites. */
export function rustIncludes(file:string,source:string,crate:string,resolvePath:IncludePath=normalized):RustIncludes{
  const paths=new Set<string>(),sources=new Set<string>();
  const tokens=rustTokens(source);
  const local=new Map<string,{body:readonly RustToken[];parameter:string;definition:RustToken}>();
  const lineOf=(token:RustToken)=>source.slice(0,token.start).split('\n').length;
  for(let index=0;index<tokens.length;index++){
    const declaration=tokens[index]!;
    if(declaration.text!=='macro_rules')continue;
    const bang=tokens[index+1],name=tokens[index+2],definition=tokens[index+3];
    if(bang?.text!=='!'||!name||!definition?.children)continue;
    const [matcher,equal,arrow,expansion,terminator,...rest]=definition.children;
    const matched=matcher?.children,parameter=matched?.[1]?.text,body=expansion?.children;
    if(matcher?.text!=='('||matched?.length!==4||matched[0]?.text!=='$'||!parameter||!/^[A-Za-z_]\w*$/.test(parameter)||
      matched[2]?.text!==':'||matched[3]?.text!=='literal'||
      equal?.text!=='='||arrow?.text!=='>'||expansion?.text!=='{'||!body||body.length!==3||
      !includes.has(body[0]!.text)||!macro(body,0)||terminator&&terminator.text!==';'||rest.length)continue;
    const usesParameter=(nodes:readonly RustToken[]):boolean=>nodes.some((token,at)=>
      token.text==='$'&&nodes[at+1]?.text===parameter||!!token.children&&usesParameter(token.children));
    if(!usesParameter(body))continue;
    const fail=()=>Error('Rust compile input: unsupported scope of '+name.text+'! in '+file+':'+lineOf(declaration));
    // Restrict expansion to lexical calls in this file. Attributes, re-exports
    // and external modules can expose a template beyond this population.
    if(tokens[index-1]?.text==='['||local.has(name.text)||rustModuleEdges(file,source,posix.dirname(file)).length)throw fail();
    walk(tokens,(scope,at)=>{
      if(scope[at]?.text!==name.text||scope[at]===name||scope[at-1]?.text==='.')return;
      if(scope[at-1]?.text==='::'||!macro(scope,at))throw fail();
    });
    local.set(name.text,{body,parameter,definition});
  }
  let generated=false;
  const decode=(name:string,args:readonly RustToken[],site:RustToken)=>{
    const add=(path:string)=>{
      paths.add(path);
      if(name==='include')sources.add(path);
    };
    const failure=()=>Error('Rust compile input: unsupported '+name+'! path in '+file+':'+lineOf(site));
    const literal=rustString(args[0]);
    if(literal!==undefined&&(args.length===1||args.length===2&&args[1]!.text===',')){
      add(resolvePath(posix.dirname(file),literal,file));return;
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
    add(resolvePath(base,variable?suffix.slice(1):suffix,file));
  };
  const definitions=new Set([...local.values()].map(template=>template.definition));
  function visit(scope:readonly RustToken[]):void{
    for(let index=0;index<scope.length;index++){
      const token=scope[index]!,args=macro(scope,index),template=local.get(token.text);
      if(args&&includes.has(token.text))decode(token.text,args,token);
      if(args&&template){
        const literal=args[0];
        if(args.length!==1||rustString(literal)===undefined)
          throw Error('Rust compile input: unsupported '+token.text+'! literal argument in '+file+':'+lineOf(token));
        const substitute=(nodes:readonly RustToken[]):RustToken[]=>nodes.flatMap((node,at)=>{
          if(node.text==='$'&&nodes[at+1]?.text===template.parameter)return [literal!];
          if(node.text===template.parameter&&nodes[at-1]?.text==='$')return [];
          return [node.children?{...node,children:substitute(node.children)}:node];
        });
        const expanded=substitute(template.body);
        decode(expanded[0]!.text,macro(expanded,0)!,token);
      }
      if(token.children&&!definitions.has(token))visit(token.children);
    }
  }
  visit(tokens);
  return {paths:[...paths],sources:[...sources],generated};
}

type Read=(path:string)=>string;
type CompileTarget={source:string;directory:string};
function compileSourcePopulation(root:string,entry:string,crate:string,read:Read,exists:(path:string)=>boolean,generatedOwned:boolean,seen=new Set<string>(),lookup=workingRepositoryEntries(root)){
  const files=new Map<string,string>(),inputs=new Set<string>(),linked=new Set<string>();
  const follow=(spelling:string,owner:string)=>{
    try{
      const resolved=repositoryInputPath(spelling,lookup);
      if(resolved.links.size){
        if(resolved.kind!=='file')throw Error('linked input has no regular target: '+resolved.path);
        for(const link of resolved.links.keys())linked.add(link);
        linked.add(resolved.path);
      }
      return resolved;
    }catch(error){throw Error('Rust compile input in '+owner+': '+String(error),{cause:error});}
  };
  const includePath:IncludePath=(base,spelling,owner)=>{
    const path=normalized(base,spelling,owner),raw=base?base+'/'+spelling:spelling;
    const resolved=follow(raw,owner);
    if(resolved.links.size&&spelling.split('/').includes('..')){
      const logical=follow(path,owner);
      if(resolved.path!==logical.path||[...resolved.links.keys()].join('\0')!==[...logical.links.keys()].join('\0'))
        throw Error('Rust compile input in '+owner+': unsupported parent traversal through a link: '+raw);
    }
    return path;
  };
  const pending=[{path:entry,directory:posix.dirname(entry)}];
  while(pending.length){
    const {path,directory}=pending.pop()!;
    const key=JSON.stringify([path,directory]);
    if(seen.has(key))continue;
    seen.add(key);
    const source=read(follow(path,path).path);files.set(path,source);
    const includes=rustIncludes(path,source,crate,includePath);
    if(includes.generated&&!generatedOwned)throw Error('Rust compile input: '+path+' uses OUT_DIR without a Cargo build owner in '+crate);
    for(const input of includes.paths)inputs.add(input);
    for(const included of includes.sources)
      pending.push({path:included,directory:posix.dirname(included)});
    for(const edge of rustModuleEdges(path,source,directory)){
      const found=edge.candidates.map(candidate=>normalized('',candidate,path)).filter(exists);
      if(found.length!==1)throw Error('Rust compile input: module '+edge.name+' in '+path+' has '+found.length+' source candidates: '+edge.candidates.join(', '));
      pending.push({path:found[0]!,directory:rustChildDirectory(found[0]!,edge.explicitPath)});
    }
  }
  return {files,inputs,linked};
}

/** A shared source is visited under each compiling package's manifest and
 * build context. Retain the package's real modules separately from embeds. */
export function cargoCompileInventory(root:string,targets:readonly CompileTarget[],builds:readonly CompileTarget[]){
  const generated=new Set(builds.map(target=>target.directory)),text=new Map<string,string>();
  const seenByCrate=new Map<string,Set<string>>(),inputs=new Map<string,Set<string>>(),modules=new Map<string,Set<string>>();
  const read=(path:string)=>{
    const known=text.get(path);if(known!==undefined)return known;
    const source=readFileSync(resolve(root,path),'utf8');text.set(path,source);return source;
  };
  const exists=(path:string)=>existsSync(resolve(root,path));
  const lookup=workingRepositoryEntries(root),entries=new Map<string,ReturnType<typeof lookup>>();
  const cached=(path:string)=>{
    if(!entries.has(path))entries.set(path,lookup(path));
    return entries.get(path);
  };
  for(const {source,directory} of targets){
    const seen=seenByCrate.get(directory)??new Set<string>();
    const includes=inputs.get(directory)??new Set<string>(),compiled=modules.get(directory)??new Set<string>();
    seenByCrate.set(directory,seen);inputs.set(directory,includes);modules.set(directory,compiled);
    const reached=compileSourcePopulation(root,source,directory,read,exists,generated.has(directory),seen,cached);
    for(const path of reached.inputs)includes.add(path);
    for(const path of reached.linked)includes.add(path);
    for(const path of reached.files.keys())compiled.add(path);
  }
  return {includes:inputs,modules};
}

type Watch={literal:string[];computed:number;environment:Set<string>};
function staticString(operand:readonly RustToken[]):string|undefined{
  if(operand.length===1)return rustString(operand[0]);
  const args=operand.length===3&&operand[0]?.text==='concat'?macro(operand,0):undefined;
  if(!args)return;
  const parts=commaOperands(args).map(staticString);
  return parts.some(part=>part===undefined)?undefined:parts.join('');
}

function stdoutDestination(operand:readonly RustToken[]):boolean{
  const destination=operand[0]?.text==='&'?operand.slice(operand[1]?.text==='mut'?2:1):operand;
  const call=destination.findIndex(token=>token.text==='(');
  if(call<0||destination[call]!.children?.length!==0)return false;
  const name=destination.slice(0,call).map(token=>token.text).join('');
  if(!['stdout','io::stdout','std::io::stdout','::std::io::stdout'].includes(name))return false;
  const tail=destination.slice(call+1);
  return tail.length===0||sameTokens(tail,'.lock()');
}

function watchFormat(tokens:readonly RustToken[],index:number,file:string,source:string):{value:string;computed:boolean;environment:boolean}|undefined{
  const method=tokens[index]?.text;
  const writes=method==='writeln'||method==='write';
  if(!writes&&method!=='println'&&method!=='print')return;
  const args=macro(tokens,index);
  if(!args?.length)return;
  const operands=commaOperands(args),formatIndex=writes?1:0;
  const operand=operands[formatIndex];
  if(!operand)return;
  const format=staticString(operand),destination=writes?operands[0]:undefined;
  const stdout=destination===undefined||stdoutDestination(destination);
  const unresolved=(subject:string,part:readonly RustToken[])=>Error('Rust build input: unresolved Cargo output '+subject+' in '+file+':'+
    source.slice(0,tokens[index]!.start).split('\n').length+' at '+source.slice(part[0]?.start,part.at(-1)?.end));
  if(format===undefined){
    if(stdout)throw unresolved('format',operand);
    return;
  }
  const [first,...later]=format.split(/\r?\n/);
  const names=['cargo:rerun-if-changed=','cargo::rerun-if-changed=','cargo:rerun-if-env-changed=','cargo::rerun-if-env-changed='];
  // If interpolation can supply the directive name, absence cannot be
  // established from a static prefix. Opaque output must be named.
  const opaque=(line:string)=>{
    const field=line.indexOf('{');
    return field>=0&&names.some(name=>name.startsWith(line.slice(0,field)));
  };
  if(later.some(line=>(stdout&&opaque(line))||names.some(name=>line.startsWith(name))))throw unresolved('format',operand);
  const name=names.find(name=>first!.startsWith(name));
  if(name){
    if(!stdout)throw unresolved('destination',destination!);
    const value=first!.slice(name.length),computed=operands.length>formatIndex+1||/[{}]/.test(value);
    const environment=name.endsWith('-env-changed=');
    if(environment&&(computed||!value))throw unresolved('environment watch',operand);
    return {value,computed,environment};
  }
  if(stdout&&opaque(first!))throw unresolved('format',operand);
  return undefined;
}

function rerunDirectives(sources:ReadonlyMap<string,string>,crate:string):Watch{
  const literal:string[]=[],environment=new Set<string>();let computed=0;
  for(const [path,source] of sources)walk(rustTokens(source),(tokens,index)=>{
    const watch=watchFormat(tokens,index,path,source);
    if(watch===undefined)return;
    if(watch.environment)environment.add(watch.value);
    else if(!watch.computed)literal.push(normalized(crate,watch.value,path));
    else computed++;
  });
  return {literal,computed,environment};
}

function rustFunction(tokens:readonly RustToken[],name:string):readonly RustToken[]|undefined{
  const start=tokens.findIndex((token,index)=>token.text==='fn'&&tokens[index+1]?.text===name);
  if(start<0)return;
  const body=tokens.find((token,index)=>index>start+1&&(token.text==='{'||token.text===';'));
  return body?.children;
}

function tokenShape(tokens:readonly RustToken[]):unknown[]{
  return tokens.map(token=>token.children?[token.text,tokenShape(token.children)]:token.text);
}
function sameTokens(tokens:readonly RustToken[],pattern:string):boolean{
  return JSON.stringify(tokenShape(tokens))===JSON.stringify(tokenShape(rustTokens(pattern)));
}

function commaOperands(tokens:readonly RustToken[]):RustToken[][]{
  const operands:RustToken[][]=[];
  let start=0;
  for(let index=0;index<tokens.length;index++){
    if(tokens[index]?.text!==',')continue;
    operands.push(tokens.slice(start,index));
    start=index+1;
  }
  if(start<tokens.length)operands.push(tokens.slice(start));
  return operands;
}

function joinedBuildPath(operand:readonly RustToken[],bases:ReadonlyMap<string,string>,file:string,fail:(operand:readonly RustToken[])=>never):string{
  const args=operand[3]?.children,path=args&&staticString(args);
  const base=bases.get(operand[0]?.text??'');
  if(operand.length!==4||base===undefined||operand[1]?.text!=='.'||operand[2]?.text!=='join'||path===undefined)
    return fail(args??operand);
  return normalized(base,path,file);
}

/** The adapter hashes a source vector and two named vendor files. Read the
 * actual operands and verify their flow into the three computed watches. */
function frontendTsrsInputs(read:Read):string[]{
  const file='compiler/frontend-tsrs/build.rs',crate=posix.dirname(file),source=read(file),tokens=rustTokens(source);
  const fail=(purpose:string,operand:readonly RustToken[]=[]):never=>{
    const first=operand[0],last=operand.at(-1);
    const line=source.slice(0,first?.start??0).split('\n').length;
    throw Error('Rust build input: unmodeled frontend-tsrs '+purpose+' in '+file+':'+line+
      (first&&last?' at '+source.slice(first.start,last.end):''));
  };
  const main=rustFunction(tokens,'main')??fail('main');
  const binding=(name:string,mutable=false)=>{
    const starts=main.flatMap((token,index)=>{
      const nameAt=index+(mutable?2:1);
      return token.text==='let'&&(!mutable||main[index+1]?.text==='mut')&&main[nameAt]?.text===name&&main[nameAt+1]?.text==='='?[nameAt]:[];
    });
    if(starts.length!==1)return fail(name+' binding',starts.map(index=>main[index]!));
    const at=starts[0]!,end=main.findIndex((token,index)=>index>at&&token.text===';');
    if(end<0)return fail(name+' binding',[main[at]!]);
    return {name:main[at]!,value:main.slice(at+2,end)};
  };
  const directory=binding('directory');
  if(!sameTokens(directory.value,'PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo crate directory"))'))
    fail('directory operand',directory.value);
  const root=binding('root');
  const bases=new Map([['directory',crate]]);
  const baseReferences=new Set([directory.name,root.name]);
  const join=(purpose:string,operand:readonly RustToken[])=>{
    const path=joinedBuildPath(operand,bases,file,part=>fail(purpose,part));
    baseReferences.add(operand[0]!);
    return path;
  };
  bases.set('root',join('root operand',root.value));
  const paths=binding('paths',true),vector=paths.value[2]?.children;
  if(paths.value.length!==3||!sameTokens(paths.value.slice(0,2),'vec!')||paths.value[2]?.text!=='['||!vector)
    return fail('paths vector',paths.value);
  const inputs=commaOperands(vector).map(operand=>join('paths operand',operand));
  const sources=rustFunction(tokens,'sources')??fail('sources collector');
  if(!sameTokens(sources,`for entry in std::fs::read_dir(directory).expect("adapter source directory") {
    let path = entry.expect("adapter source entry").path();
    if path.is_dir() { sources(&path, paths); }
    else if path.extension().is_some_and(|ext| ext == "rs") { paths.push(path); }
  }`))fail('sources collector',sources);
  const calls=main.filter((token,index)=>token.text==='sources'&&main[index+1]?.text==='(');
  if(calls.length!==1)return fail('sources call',calls);
  const call=main[main.indexOf(calls[0]!)+1]!,[directoryOperand,collection]=commaOperands(call.children!);
  if(directoryOperand?.[0]?.text!=='&'||!collection||!sameTokens(collection,'&mut paths'))return fail('sources operand',[call]);
  inputs.push(join('sources directory',directoryOperand.slice(1)));
  const sort=main.findIndex((token,index)=>token.text==='paths'&&main[index+1]?.text==='.'&&main[index+2]?.text==='sort');
  const loop=main.findIndex((token,index)=>token.text==='for'&&main[index+3]?.text==='paths');
  const body=main[loop+4]?.children;
  if(sort<0||!sameTokens(main.slice(sort,sort+5),'paths.sort();'))fail('paths sort',main.slice(sort,sort+1));
  if(loop<0||!sameTokens(main.slice(loop,loop+4),'for path in paths')||
    !body||!sameTokens(body.slice(0,4),'println!("cargo:rerun-if-changed={}", path.display());'))
    fail('paths watch loop',main.slice(loop,loop+4));
  const references=new Set([paths.name,collection[2],main[sort],main[loop+3]]);
  for(const name of ['upstream','manifest']){
    const {name:definition,value}=binding(name),watchIndex=main.indexOf(definition)+value.length+3;
    if(!sameTokens(main.slice(watchIndex,watchIndex+4),`println!("cargo:rerun-if-changed={}", ${name}.display());`))
      fail(name+' watch operand',main.slice(watchIndex,watchIndex+4));
    inputs.push(join(name+' path operand',value));
  }
  walk(main,(list,index)=>{
    const token=list[index]!;
    if(token.text==='paths'&&!references.has(token))fail('paths mutation',[token]);
    if(bases.has(token.text)&&!baseReferences.has(token))fail('path base use',[token]);
  });
  return inputs;
}

/** Read the generator table's arrays, including source-local constants
 * referenced by an entry. An unsupported expression must name the operand. */
function generatorInputs(read:Read):string[]{
  const file='tooling/cli/src/generator_inputs.rs',source=read(file),tokens=rustTokens(source);
  const fail=(purpose:string,operand:readonly RustToken[],name='GENERATORS'):never=>{
    const first=operand[0],last=operand.at(-1);
    const line=first?source.slice(0,first.start).split('\n').length:1;
    const expression=first&&last?source.slice(first.start,last.end):name;
    throw Error('Rust build input: unresolved generator '+purpose+' in '+file+':'+line+' at '+expression);
  };
  const constant=(name:string,operand:readonly RustToken[]):readonly RustToken[]=>{
    const starts=tokens.flatMap((token,index)=>token.text==='const'&&tokens[index+1]?.text===name?[index]:[]);
    if(starts.length!==1)return fail('constant '+name,operand);
    const start=starts[0]!,end=tokens.findIndex((token,index)=>index>start&&token.text===';');
    const equal=tokens.findIndex((token,index)=>index>start&&index<end&&token.text==='=');
    if(equal<0)return fail('constant '+name,operand);
    return tokens.slice(equal+1,end);
  };
  const dereference=(operand:readonly RustToken[]):readonly RustToken[]=>{
    let value=operand;
    const seen=new Set<string>();
    while(value.length===1&&!value[0]?.literal&&/^[A-Za-z_]\w*$/.test(value[0]?.text??'')){
      const name=value[0]!.text;
      if(seen.has(name))return fail('constant cycle '+name,operand);
      seen.add(name);
      value=constant(name,operand);
    }
    return value;
  };
  const array=(operand:readonly RustToken[]):RustToken[][]=>{
    const value=dereference(operand),items=value[1]?.children;
    if(value.length!==2||value[0]?.text!=='&'||value[1]?.text!=='['||!items)return fail('array',operand);
    return commaOperands(items);
  };
  const string=(operand:readonly RustToken[]):string=>{
    const resolved=dereference(operand),literal=rustString(resolved[0]);
    if(resolved.length!==1||literal===undefined)return fail('operand',operand);
    return literal;
  };
  return array(constant('GENERATORS',[])).flatMap(operand=>{
    const row=dereference(operand),contents=row[0]?.children;
    if(row.length!==1||row[0]?.text!=='('||!contents)return fail('row',operand);
    const fields=commaOperands(contents);
    if(fields.length!==2)return fail('row fields',operand);
    string(fields[0]!);
    return array(fields[1]!).map(input=>normalized('tooling/cli',string(input),file));
  });
}

/** This builder hashes a literal vector and a recursively collected subtree.
 * Derive both operands from the builder, and refuse a new mutation or an
 * unrecognized producer of the watched vector. */
function depsInputs(read:Read):string[]{
  const file='tooling/deps/build.rs',crate=posix.dirname(file),source=read(file),tokens=rustTokens(source);
  const fail=(purpose:string,token?:RustToken):never=>{
    const line=source.slice(0,token?.start??0).split('\n').length;
    throw Error('Rust build input: unmodeled '+purpose+' in '+file+':'+line+(token?' at '+token.text:''));
  };
  const main=rustFunction(tokens,'main')??fail('dependency report main');
  const collector=rustFunction(tokens,'collect')??fail('dependency report collector');
  if(!sameTokens(collector,`if path.is_dir() {
    for entry in std::fs::read_dir(path).expect("dependency report inputs") {
      collect(&entry.expect("input entry").path(), files);
    }
  } else { files.push(path.to_owned()); }`))fail('dependency report collector',collector[0]);
  const binding=main.findIndex((token,index)=>token.text==='let'&&main[index+2]?.text==='files');
  if(binding<0)fail('dependency report files binding');
  const roots=main.flatMap((token,index)=>token.text==='let'&&
    main[index+(main[index+1]?.text==='mut'?2:1)]?.text==='root'?[index]:[]);
  const root=roots[0]??-1,rootEnd=main.findIndex((token,index)=>index>root&&token.text===';');
  if(roots.length!==1||rootEnd>=binding||
    !sameTokens(main.slice(root,rootEnd+1),'let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("crate root"));'))
    fail('dependency report crate root',main[root]);
  if(!sameTokens(main.slice(binding,binding+6),'let mut files = vec!'))fail('dependency report files vector',main[binding]);
  const vector=main[binding+6];
  if(vector?.text!=='['||!vector.children||main[binding+7]?.text!==';')return fail('dependency report files vector',vector);
  const bases=new Map([['root',crate]]);
  const join=(operand:readonly RustToken[])=>joinedBuildPath(operand,bases,file,part=>fail('dependency report path operand',part[0]));
  const paths=commaOperands(vector.children).map(join);
  const collect=main[binding+9]?.children??fail('dependency report collect call',main[binding+8]);
  if(main[binding+8]?.text!=='collect'||collect[0]?.text!=='&'||!sameTokens(collect.slice(5),', &mut files'))
    fail('dependency report collect call',main[binding+8]);
  paths.push(join(collect.slice(1,5)));
  const sort=main.findIndex((token,index)=>token.text==='files'&&main[index+2]?.text==='sort');
  if(sort<0||!sameTokens(main.slice(sort,sort+5),'files.sort();'))fail('dependency report sort',main[sort]);
  const loop=main.findIndex((token,index)=>token.text==='for'&&main[index+3]?.text==='files');
  const body=main[loop+4]?.children;
  if(loop<0||!sameTokens(main.slice(loop,loop+4),'for path in files')||
    !body||!sameTokens(body.slice(0,4),'println!("cargo:rerun-if-changed={}", path.display());'))
    fail('dependency report watch loop',main[loop]);
  const known=new Set([main[binding+2],collect[8],main[sort],main[loop+3]]);
  walk(main,(list,index)=>{
    const token=list[index]!;
    if(token.text==='files'&&!known.has(token))fail('dependency report files operand',token);
  });
  return paths;
}

/** Verify which values the build watches and embeds before projecting its
 * shared recipe. Every use of a producer or its output must be accounted for. */
function oracleInputs(read:Read):string[]{
  const crate=posix.dirname(oracleRecipe),file=crate+'/build.rs',source=read(file),tokens=rustTokens(source);
  const fail=(purpose:string,token?:RustToken):never=>{
    const line=source.slice(0,token?.start??0).split('\n').length;
    throw Error('Rust build input: unmodeled oracle '+purpose+' in '+file+':'+line+(token?' at '+token.text:''));
  };
  const matches=(scope:readonly RustToken[],pattern:string):RustToken[][]=>{
    const shape=rustTokens(pattern),key=JSON.stringify(tokenShape(shape));
    return scope.flatMap((_,index)=>{
      const candidate=scope.slice(index,index+shape.length);
      return JSON.stringify(tokenShape(candidate))===key?[candidate]:[];
    });
  };
  const recipeModule='oracle-recipe-paths.rs';
  if(matches(tokens,'#[path = "oracle-recipe-paths.rs"] mod oracle_recipe_paths; use oracle_recipe_paths::{SOURCE, inputs};').length!==1)
    fail('recipe module',tokens.find(token=>token.text==='oracle_recipe_paths'));
  const moduleTokens=rustTokens(read(crate+'/'+recipeModule));
  if(matches(moduleTokens,'pub(crate) const SOURCE: &str = "oracle-runtime.ts";').length!==1)
    throw Error('Rust build input: unmodeled oracle SOURCE declaration in '+crate+'/'+recipeModule);
  const main=rustFunction(tokens,'main')??fail('main');
  const allowed=new Set<RustToken>();
  const forms:ReadonlyArray<readonly [subject:string,pattern:string]>=[
    ['root','let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo package directory"));'],
    ['source','let source = fs::read_to_string(root.join(SOURCE)).expect("read oracle-runtime.ts");'],
    ['paths','let mut paths = BTreeSet::new();'],
    ['execution',`let execution = inputs(&root, &source, "EXECUTION_INPUTS", '[', ']', &mut paths);`],
    ['recipe',`let recipe = inputs(&root, &source, "RECIPE_INPUTS", '{', '}', &mut paths);`],
    ['rust','let mut rust = String::from("pub(super) const EXECUTION_FILES: &[(&str, &[u8])] = &[\\n");'],
    ['execution','for (_, asset) in execution { writeln!(rust, "    {},", embedded(asset)).expect("write Rust source"); }'],
    ['recipe','for (role, asset) in &recipe { writeln!(rust, "pub(super) const {role}: (&str, &[u8]) = {};", embedded(asset)).expect("write Rust source"); }'],
    ['recipe','for (role, _) in recipe { writeln!(rust, "    {role},").expect("write Rust source"); }'],
    ['rust','rust.push_str("];\\n");'],
    ['rust','rust.push_str("pub(super) const RECIPE_FILES: &[(&str, &[u8])] = &[\\n");'],
    ['SOURCE','paths.insert(SOURCE);'],
    ['paths','for path in paths { println!("cargo:rerun-if-changed={path}"); }'],
    ['rust','fs::write(output.join("oracle_inputs.rs"), rust).expect("write generated oracle inputs");'],
  ];
  for(const [subject,pattern] of forms){
    const sites=matches(main,pattern);
    const expected=pattern==='rust.push_str("];\\n");'?2:1;
    if(sites.length!==expected)fail(subject+' producer or consumer',main.find(token=>token.text===subject));
    for(const site of sites)walk(site,(list,index)=>{allowed.add(list[index]!);});
  }
  const owners=new Set(['root','source','paths','execution','recipe','inputs','SOURCE','rust','embedded']);
  walk(main,(list,index)=>{
    const token=list[index]!;
    if(owners.has(token.text)&&!allowed.has(token))fail('input producer',token);
  });
  const embedded=rustFunction(tokens,'embedded');
  if(!embedded||!sameTokens(embedded,'format!("({asset:?}, include_bytes!(concat!(env!(\\"CARGO_MANIFEST_DIR\\"), \\"/{asset}\\")))")'))
    fail('embedded path operand',embedded?.[0]);
  return [oracleRecipe,...oracleRecipePaths(read(oracleRecipe),oracleRecipe).map(path=>posix.join(crate,path))];
}

function emittedRoots(binary:SourceBinary,read:Read):string[]{
  return [sourceRoots,...binarySourceRoots(binary,read(sourceRoots),read)];
}

type BuildRecipe={
  computed:number;
  paths?:(read:Read)=>string[];
  identityPaths?:(read:Read)=>string[];
  recipeInputs?:readonly string[];
};
// Computed watches are expanded from the source populations their builders
// already enumerate. Unknown computed directives fail before selection.
const recipes:Readonly<Record<string,BuildRecipe>>={
  'build/build.rs':{computed:3,recipeInputs:['build/node-deps/recipes.json'],paths:read=>{
    const recipe='build/node-deps/recipes.json',files=Object.keys((JSON.parse(read(recipe)) as {files:Record<string,string>}).files);
    return [recipe,'.tool-versions',...files.map(file=>normalized('third_party/node-source',file,recipe))];
  }},
  'compiler/frontend-ts/build.rs':{computed:2,paths:read=>{
    const source=read('compiler/frontend-ts/build_support.rs');
    const dirs=[...source.matchAll(/^\s*\("[^"]+", "(compiler\/[^"]+)"\),$/gm)].map(match=>match[1]!);
    if(!dirs.length)throw Error('Rust build input: compiler/frontend-ts/build_support.rs names no stamp crates');
    return ['Cargo.toml','Cargo.lock',...dirs];
  }},
  'compiler/frontend-tsrs/build.rs':{computed:3,paths:frontendTsrsInputs},
  // The build watches the release's SHA256SUMS and every file it lists: it
  // verifies them all before generating, and reads only listed files.
  'compiler/unicode/build.rs':{computed:3,paths:read=>{
    const file='compiler/unicode/build.rs',source=read(file);
    const directory=/^const UCD_DIR: &str = "([^"]+)";$/m.exec(source)?.[1];
    if(!directory)throw Error('Rust build input: unresolved Unicode release directory in '+file);
    const release=posix.join('compiler/unicode',directory),sums=normalized(release,'SHA256SUMS',file);
    const listed=read(sums).split('\n').filter(line=>line!=='').map(line=>{
      const name=/^[0-9a-f]{64}  (.+)$/.exec(line)?.[1];
      if(!name)throw Error('Rust build input: malformed line in '+sums+': '+line);
      return normalized(release,name,sums);
    });
    if(!listed.length)throw Error('Rust build input: '+sums+' lists no files');
    return [sums,...listed];
  }},
  'tooling/cli/build.rs':{computed:3,recipeInputs:[sourceRoots,oracleRecipe],paths:generatorInputs,identityPaths:read=>emittedRoots('nts',read)},
  'tooling/bench/build.rs':{computed:2,recipeInputs:[sourceRoots,oracleRecipe],identityPaths:read=>emittedRoots('nts-bench',read)},
  'tooling/deps/build.rs':{computed:1,paths:depsInputs},
  'tooling/differential/build.rs':{computed:1,recipeInputs:[oracleRecipe],paths:oracleInputs},
};

function buildRecipe(entry:string):BuildRecipe|undefined{
  return Object.hasOwn(recipes,entry)?recipes[entry]:undefined;
}

/** Sources or data that can alter the build program's watch population. */
export function cargoBuildProducers(root:string,builds:readonly CompileTarget[]):Set<string>{
  const producers=new Set<string>();
  const read=(path:string)=>readFileSync(resolve(root,path),'utf8'),exists=(path:string)=>existsSync(resolve(root,path));
  for(const {source,directory} of builds){
    const {files,inputs,linked}=compileSourcePopulation(root,source,directory,read,exists,false);
    for(const path of [...files.keys(),...inputs,...linked,...(buildRecipe(source)?.recipeInputs??[])])producers.add(path);
  }
  return producers;
}

/** Keep compiler inputs separate from Cargo's emitted watch population. */
export function cargoBuildInventory(root:string,entry:string,crate:string,read:Read=path=>readFileSync(resolve(root,path),'utf8')){
  const {files:sources,inputs,linked}=compileSourcePopulation(root,entry,crate,read,path=>existsSync(resolve(root,path)),false);
  const {literal,computed,environment}=rerunDirectives(sources,crate);
  const recipe=buildRecipe(entry);
  if(computed!==(recipe?.computed??0))
    throw Error('Rust build input: unresolved computed cargo:rerun-if-changed in '+entry+
      ' (found '+computed+', declared '+(recipe?.computed??0)+')');
  // Both kinds of explicit rerun directives disable Cargo's default scan.
  const behavioralWatches=new Set([...literal,...(recipe?.paths?.(read)??[])]);
  // emit_source_identity watches the bytes that contribute to version
  // metadata. Other watches can affect the behavior of the built package.
  const watches=new Set([...behavioralWatches,...(recipe?.identityPaths?.(read)??[])]);
  return {compiles:new Set([...sources.keys(),...inputs]),linked,watches,behavioralWatches,environment,
    defaultWatch:watches.size===0&&environment.size===0};
}

export function cargoBuildInputScopes(root:string,entry:string,crate:string,read?:Read){
  const {compiles,linked,watches,behavioralWatches,defaultWatch}=cargoBuildInventory(root,entry,crate,read);
  const common=[...compiles,...linked,...defaultWatch?[crate||'.']:[]];
  return {all:[...new Set([...common,...watches])],behavioral:[...new Set([...common,...behavioralWatches])]};
}

export function cargoBuildInputs(root:string,entry:string,crate:string,read?:Read):string[]{
  return cargoBuildInputScopes(root,entry,crate,read).all;
}

export function coversCompileInput(paths:ReadonlySet<string>,path:string):boolean{
  for(let part=path;;part=posix.dirname(part)){
    if(paths.has(part))return true;
    if(posix.dirname(part)===part)return false;
  }
}
