import {realpathSync,statSync} from 'node:fs';
import {isAbsolute,relative,resolve,sep} from 'node:path';
import {cargoOutput} from './cargo.ts';
import {ToolingInstrumentError} from './step-result.ts';

type Target={name:string;kind:string[];src_path:string};
export type CompilerArtifact={reason:'compiler-artifact';package_id:string;manifest_path:string;target:Target;
  filenames:string[];executable:string|null;profile:{debuginfo:number|string|null;test:boolean};fresh:boolean};
const nonempty=(value:unknown):value is string=>typeof value==='string'&&value.length>0;
const path=(value:unknown):value is string=>typeof value==='string'&&isAbsolute(value);
const target=(row:Partial<Target>|undefined):row is Target=>!!row&&nonempty(row.name)&&path(row.src_path)&&
  Array.isArray(row.kind)&&row.kind.length>0&&row.kind.every(nonempty);
const invalid=(why:string,cause?:unknown)=>new ToolingInstrumentError('tooling-setup','Cargo compiler-artifact: '+why,{cause});

/** Shape only identifies a candidate. Compiler stdout shares this stream. */
export function compilerArtifact(line:string):CompilerArtifact|undefined{
  if(!line.trimStart().startsWith('{'))return;
  let row:Partial<CompilerArtifact>|null;
  try{row=JSON.parse(line) as Partial<CompilerArtifact>|null;}catch{return;}
  if(row?.reason!=='compiler-artifact'||!nonempty(row.package_id)||!path(row.manifest_path)||!target(row.target)||
    !Array.isArray(row.filenames)||!row.filenames.length||!row.filenames.every(path)||
    row.executable!==null&&!path(row.executable)||typeof row.fresh!=='boolean'||typeof row.profile?.test!=='boolean'||
    !(row.profile.debuginfo===null||typeof row.profile.debuginfo==='number'||typeof row.profile.debuginfo==='string'))return;
  return row as CompilerArtifact;
}

type Inventory={packages:{id:string;manifest_path:string;targets:Target[]}[];resolve:{nodes:{id:string}[]}|null};
type Invocation={cwd:string;env:NodeJS.ProcessEnv;profileDirectory:string;args:readonly string[]};
function resolutionFlags(args:readonly string[]):string[]{
  const flags:string[]=[];
  for(let at=0;at<args.length;at++){
    const arg=args[at]!;
    if(arg==='--')break;
    if(arg==='--features'||arg==='-F')flags.push(arg,args[++at]!);
    else if(arg==='--all-features'||arg==='--no-default-features'||arg.startsWith('--features=')||arg.startsWith('-F')&&arg.length>2)flags.push(arg);
  }
  return flags;
}
const inside=(root:string,file:string)=>{
  const part=relative(root,file);
  return part!==''&&part!=='..'&&!part.startsWith('..'+sep)&&!isAbsolute(part);
};

/** Acquire Cargo's independent workspace and bind each emitted artifact to
 * the selected profile and real outputs before a caller promotes it. */
export function cargoArtifactVerifier({cwd,env,profileDirectory,args}:Invocation){
  let inventory:Inventory;
  try{
    inventory=JSON.parse(cargoOutput(['metadata','--format-version','1','--offline',...resolutionFlags(args)],
      {cwd,env,encoding:'utf8',stdio:['ignore','pipe','pipe'],maxBuffer:1<<28})) as Inventory;
    if(!Array.isArray(inventory.packages)||!Array.isArray(inventory.resolve?.nodes)||
      inventory.packages.some(pkg=>!pkg||!nonempty(pkg.id)||!path(pkg.manifest_path)||!Array.isArray(pkg.targets)||!pkg.targets.every(target))||
      inventory.resolve.nodes.some(node=>!node||!nonempty(node.id)))throw Error('invalid resolved workspace inventory');
  }catch(error){throw invalid('cannot read resolved workspace in '+cwd,error);}
  const resolved=new Set(inventory.resolve!.nodes.map(node=>node.id));
  const packages=new Map(inventory.packages.filter(pkg=>resolved.has(pkg.id)).map(pkg=>[pkg.id,pkg]));
  let physicalProfile:string|undefined;
  return (row:CompilerArtifact):void=>{
    const pkg=packages.get(row.package_id);
    if(!pkg)throw invalid('unknown resolved package '+row.package_id);
    if(pkg.manifest_path!==row.manifest_path||!pkg.targets.some(entry=>entry.name===row.target.name&&
      resolve(entry.src_path)===resolve(row.target.src_path)&&entry.kind.join('\0')===row.target.kind.join('\0')))
      throw invalid('unknown target '+row.target.name+' for '+row.package_id+' at '+row.target.src_path);
    if(row.executable!==null&&!row.filenames.includes(row.executable))throw invalid('unlisted executable '+row.executable);
    for(const file of row.filenames){
      try{
        physicalProfile??=realpathSync(profileDirectory);
        const physicalFile=realpathSync(file);
        if(!inside(physicalProfile,physicalFile)||!statSync(physicalFile).isFile())
          throw Error('output is not a regular file under '+profileDirectory);
      }catch(error){throw invalid('invalid output '+file+' for '+row.package_id+' / '+row.target.name,error);}
    }
  };
}
