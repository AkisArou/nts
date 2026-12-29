// What Cargo's artifact report says of a Rust test build: its exit, and the
// target each test executable was built from. Cargo, rather than executable
// filename conventions, names the target.
import {readFileSync} from 'node:fs';
import {isAbsolute,relative,sep} from 'node:path';

type RustTarget={package:string;name:string;kind:string[];source:string};
const inside=(root:string,path:string)=>{const part=relative(root,path);return !isAbsolute(part)&&part!=='..'&&!part.startsWith('..'+sep);};
function fail(message:string):never{throw Error('Rust test artifacts: '+message);}

/** Cargo's exit, from its owner's artifact report. */
function testBuildStatus(value:unknown):number{
  if(!value||typeof value!=='object')fail('missing Cargo artifact evidence');
  const row=value as {version?:unknown;status?:unknown;buildFinished?:unknown;artifacts?:unknown;buildNamespace?:unknown;buildScripts?:unknown};
  if(row.version!==1&&row.version!==2||typeof row.status!=='number'||!Number.isInteger(row.status)||row.status<0||row.status>255
    ||typeof row.buildFinished!=='boolean'||!Array.isArray(row.artifacts)
    ||row.version===2&&(typeof row.buildNamespace!=='string'||!isAbsolute(row.buildNamespace)||!Array.isArray(row.buildScripts)))fail('invalid Cargo completion evidence');
  return row.status;
}
export function readTestBuildStatus(file:string):number{return testBuildStatus(JSON.parse(readFileSync(file,'utf8')));}

function testArtifactTargets(value:unknown,root:string):Map<string,RustTarget>{
  if(!value||typeof value!=='object')fail('missing Cargo artifact evidence');
  const evidence=value as {version?:unknown;status?:unknown;buildFinished?:unknown;artifacts?:unknown};
  testBuildStatus(value);
  if(evidence.version!==1&&evidence.version!==2||evidence.status!==0||evidence.buildFinished!==true||!Array.isArray(evidence.artifacts))fail('incomplete Cargo artifact evidence');
  const targets=new Map<string,RustTarget>();
  for(const row of evidence.artifacts){
    if(!row||typeof row!=='object')fail('invalid Cargo artifact');
    const artifact=row as {executable?:unknown;package_id?:unknown;profile?:{test?:unknown};target?:{name?:unknown;kind?:unknown;src_path?:unknown}};
    if(artifact.profile?.test!==true||artifact.executable===null||artifact.executable===undefined)continue;
    const target=artifact.target;
    if(typeof artifact.executable!=='string'||!isAbsolute(artifact.executable)||typeof artifact.package_id!=='string'
      ||!target||typeof target.name!=='string'||typeof target.src_path!=='string'||!isAbsolute(target.src_path)
      ||!inside(root,target.src_path)||!Array.isArray(target.kind)||target.kind.some(kind=>typeof kind!=='string'))fail('invalid test target identity');
    const identity:RustTarget={package:artifact.package_id,name:target.name,kind:target.kind,source:relative(root,target.src_path).split(sep).join('/')};
    const previous=targets.get(artifact.executable);if(previous&&JSON.stringify(previous)!==JSON.stringify(identity))fail('conflicting target for '+artifact.executable);
    targets.set(artifact.executable,identity);
  }
  if(!targets.size)fail('Cargo named no test executable');
  return targets;
}
export const readTestArtifactTargets=(path:string,root:string)=>testArtifactTargets(JSON.parse(readFileSync(path,'utf8')) as unknown,root);
