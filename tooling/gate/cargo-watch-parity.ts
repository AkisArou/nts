import {existsSync,readFileSync,readdirSync,statSync} from 'node:fs';
import {basename,dirname,isAbsolute,join,relative,resolve,sep} from 'node:path';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {cargoCompileTargets,cargoMetadata} from './cargo-inputs.ts';
import {cargoBuildInventory,cargoIncludeInputs} from './rust-compile-inputs.ts';
import {runTestProfile} from './test-profile.ts';
import {durableRecord} from './durable-record.ts';

type BuildScript={package_id:string;out_dir:string};
type Artifact={package_id:string;target:{kind:string[];src_path:string};filenames:string[]};
type CargoReceipt={version:number;status:number;buildFinished:boolean;buildNamespace:string;invocation:{cwd:string};artifacts:Artifact[];buildScripts:BuildScript[]};

function local(root:string,path:string):string|undefined{
  const file=relative(root,resolve(path));
  return isAbsolute(file)||file==='..'||file.startsWith('..'+sep)?undefined:file.split(sep).join('/')||'.';
}

function covers(paths:ReadonlySet<string>,path:string):boolean{
  if(paths.has('.'))return true;
  for(let part=path;;part=dirname(part)){
    if(paths.has(part))return true;
    if(dirname(part)===part)return false;
  }
}

/** A directory watch already contains every explicit watch below it. */
function watchRoots(paths:ReadonlySet<string>):Set<string>{
  return new Set([...paths].filter(path=>!(path!=='.'&&covers(paths,dirname(path)))));
}

function reportedWatches(root:string,directory:string,output:string):Set<string>{
  const paths=new Set<string>();
  for(const line of output.split(/\r?\n/)){
    const raw=/^cargo::?rerun-if-changed=(.*)$/.exec(line)?.[1];
    if(raw===undefined)continue;
    const path=raw&&local(root,resolve(root,directory,raw));
    if(!path)throw Error('Cargo watch has no repository path: '+directory+' emitted '+JSON.stringify(raw));
    paths.add(path);
  }
  return paths;
}

function depInfo(artifact:Artifact):string[]{
  const paths=new Set<string>();
  for(const file of artifact.filenames){
    if(artifact.target.kind.includes('custom-build')){
      const hash=/-([a-f0-9]+)$/.exec(dirname(file))?.[1];
      if(hash)paths.add(join(dirname(file),'build_script_build-'+hash+'.d'));
    }else if(basename(dirname(file))==='deps'){
      const name=basename(file);
      const stem=/^lib(.+)\.(?:rlib|rmeta|so|dylib|a|dll)$/.exec(name)?.[1]??name;
      paths.add(join(dirname(file),stem+'.d'));
    }else{
      // Cargo publishes binaries needed by integration tests at the profile
      // root. Their rustc dep-info belongs to the exact linked deps artifact.
      const parent=dirname(file),directory=basename(parent)==='examples'?parent:join(parent,'deps');
      const prefix=basename(file).replaceAll('-','_')+'-';
      const published=statSync(file,{bigint:true});
      for(const name of readdirSync(directory).filter(name=>name.startsWith(prefix)&&/^[a-f0-9]+$/.test(name.slice(prefix.length)))){
        const target=join(directory,name),compiled=statSync(target,{bigint:true});
        if(compiled.dev===published.dev&&compiled.ino===published.ino)paths.add(target+'.d');
      }
    }
  }
  return [...paths].filter(existsSync);
}

function depInfoInputs(root:string,file:string):Set<string>{
  const line=readFileSync(file,'utf8').split('\n')[0]!;
  const colon=line.search(/(?<!\\):\s/);
  if(colon<0)throw Error('Unreadable Cargo dep-info: '+file);
  return new Set(line.slice(colon+1).trim().split(/(?<!\\)\s+/).flatMap(word=>{
    const path=word&&local(root,resolve(root,word.replaceAll('\\ ',' ')));
    return path?[path]:[];
  }));
}

function compare(owner:string,expected:ReadonlySet<string>,actual:ReadonlySet<string>,what:string,problems:string[]):void{
  for(const path of actual)if(!expected.has(path))problems.push(owner+' '+what+' emitted but not decoded: '+path);
  for(const path of expected)if(!actual.has(path))problems.push(owner+' '+what+' decoded but not emitted: '+path);
}

export function checkCargoWatches(root:string,receipt:CargoReceipt):{builders:number;watches:number;depInfo:number;problems:string[]}{
  if(receipt.version!==2||receipt.status!==0||!receipt.buildFinished||receipt.invocation?.cwd!==root||
    !isAbsolute(receipt.buildNamespace)||!Array.isArray(receipt.artifacts)||!Array.isArray(receipt.buildScripts))
    throw Error('Cargo watch parity needs a complete workspace Cargo invocation from '+root);
  const metadata=cargoMetadata(root),{builds,sources}=cargoCompileTargets(metadata,root);
  const packages=new Map(metadata.packages.map(pkg=>[pkg.id,local(root,dirname(pkg.manifest_path))]));
  const includes=cargoIncludeInputs(root,sources,builds),owned=new Map<string,ReadonlySet<string>>();
  const problems:string[]=[];
  let watches=0,depFiles=0;
  for(const {source,directory} of builds){
    const decoded=cargoBuildInventory(root,source,directory);
    const expected=new Set(decoded.watches);
    if(decoded.defaultWatch)expected.add(directory||'.');
    owned.set(directory,expected);
    const scripts=receipt.buildScripts.filter(script=>(packages.get(script.package_id)??null)===(directory||'.'));
    if(!scripts.length)throw Error('Cargo did not report a build-script execution for '+source);
    for(const script of scripts){
      if(!isAbsolute(script.out_dir)||local(receipt.buildNamespace,script.out_dir)===undefined)
        throw Error(source+' reported OUT_DIR outside Cargo’s build namespace: '+script.out_dir);
      const output=join(dirname(script.out_dir),'output');
      const actual=reportedWatches(root,directory,readFileSync(output,'utf8'));
      watches+=actual.size;
      if(!actual.size)actual.add(directory||'.');
      compare(source,watchRoots(expected),watchRoots(actual),'watch',problems);
    }
    const compiled=receipt.artifacts.filter(artifact=>artifact.target.kind.includes('custom-build')&&local(root,artifact.target.src_path)===source);
    if(!compiled.length)throw Error('Cargo did not report a build-script artifact for '+source);
    for(const artifact of compiled){
      const files=depInfo(artifact);
      if(!files.length)throw Error('Cargo did not write build-script dep-info for '+source);
      for(const file of files){
        depFiles++;
        compare(source,decoded.compiles,depInfoInputs(root,file),'build-script dep-info',problems);
      }
    }
  }
  const namespace=local(root,receipt.buildNamespace);
  for(const artifact of receipt.artifacts){
    const packageDirectory=packages.get(artifact.package_id);
    const source=local(root,artifact.target.src_path);
    if(packageDirectory===undefined||source===undefined||artifact.target.kind.includes('custom-build'))continue;
    const directory=packageDirectory==='.'?'':packageDirectory;
    const files=depInfo(artifact);
    if(!files.length)throw Error('Cargo did not write target dep-info for '+source);
    for(const file of files){
      depFiles++;
      for(const path of depInfoInputs(root,file)){
        // Rust sources follow their compile targets; build outputs belong to
        // Cargo's receipts. Repository data (including generated embeds) must
        // be in the owning package's decoded include or watch inventory.
        if(path.endsWith('.rs')||namespace&&(path===namespace||path.startsWith(namespace+'/')))continue;
        if(!includes.get(directory)?.has(path)&&!covers(owned.get(directory)??new Set(),path))
          problems.push(source+' target dep-info emitted but not decoded: '+path);
      }
    }
  }
  return {builders:builds.length,watches,depInfo:depFiles,problems:[...new Set(problems)].sort()};
}

runAsCommand(import.meta.url,async()=>{
  const root=process.cwd(),run=process.env.NTS_GATE_RUN_DIR;
  if(!run||!isAbsolute(run))throw Error('cargo-watch-parity requires an owned gate run directory');
  const receipt=join(run,'cargo-watch-parity.cargo.json');
  const status=await runTestProfile('workspace',['--no-run','--locked','--offline'],process.env,root,{artifacts:receipt});
  if(status!==0)return status;
  const result=checkCargoWatches(root,JSON.parse(readFileSync(receipt,'utf8')) as CargoReceipt);
  durableRecord(join(run,'cargo-watch-parity.json'),result);
  console.log('Cargo watch parity: '+result.builders+' build scripts, '+result.watches+' explicit watches, '+result.depInfo+' dep-info files');
  for(const problem of result.problems)console.error(problem);
  return result.problems.length?1:0;
});
