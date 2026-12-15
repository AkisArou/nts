// Launch and cleanup authenticate the same durable run temporary receipt.
import {lstatSync,readFileSync,realpathSync} from 'node:fs';
import {basename,dirname,join} from 'node:path';
import {ENVIRONMENT_CONTEXT} from '../differential/oracle-seal/main.ts';
import {durableRecord} from './durable-record.ts';
import type {Context} from './environment-types.ts';
import {hostEnvironment} from './host-environment.ts';
import {assertRunTemporary,type RunTemporary} from './run-temporary.ts';
import {INVOCATION,validTemporaryPlacement,type TemporaryPlacement} from './run-temporary-placement.ts';
import {lockStateFile} from './state-file.ts';
import {assertStateVersion} from './state-version.ts';

export const RUN_DIAGNOSTIC_BYTES=64*2**20;
export const RUN_DIAGNOSTIC_FILES=4096;
type Identity={path:string;dev:number;ino:number;uid:number};
export type Diagnostics={path:string;bytes:number;files:number;capped:boolean;cap_bytes:number;cap_files:number};
type DiagnosticPublication={version:1;stage:string;directory:Identity;manifest_sha256:string;result:Diagnostics};
export type TemporaryDisposition={path:string;state:string;bytes:number;run:string;enclosing?:string;diagnostics?:Diagnostics};
// Accepted launchers and historical runners can exchange v1 receipts. The
// acquisition placement is additive, and older receipts omit it.
type LaunchBinding={unit:string;boundTo:string;slice?:string};
export type Receipt={version:1;token:string;run:string;temporary:RunTemporary;parent:Identity;owner:string;unit:string;invocation:string;placement?:TemporaryPlacement;bindings?:LaunchBinding[];backstop:string;diagnostics?:DiagnosticPublication;closed?:TemporaryDisposition};
export const TOKEN='.nts-run-token';
const unitName=/^[a-zA-Z0-9_.:@-]+\.(?:slice|service|scope)$/;
export const sliceName=/^[a-zA-Z0-9_:.-]+\.slice$/;
const uuid=(value:unknown):value is string=>typeof value==='string'&&value.length===36&&/^[a-f0-9]{8}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{4}-[a-f0-9]{12}$/.test(value);
function processBirth(value:unknown):value is string{
  if(typeof value!=='string')return false;
  const parts=value.split(' ');
  return parts.length===3&&uuid(parts[0])&&parts.slice(1).every(text=>{
    const number=Number(text);return Number.isSafeInteger(number)&&number>0&&String(number)===text;
  });
}
export const identity=(path:string):Identity=>{
  const s=lstatSync(path);
  if(!s.isDirectory()||s.isSymbolicLink()||s.uid!==process.getuid?.()||realpathSync(path)!==path)throw Error('run temporary parent is not an owned physical directory: '+path);
  return {path,dev:s.dev,ino:s.ino,uid:s.uid};
};
function sameParent(receipt:Receipt):void{
  if(JSON.stringify(identity(receipt.parent.path))!==JSON.stringify(receipt.parent))throw Error('run temporary parent identity changed: '+receipt.run);
}
export const diagnosticPath=(r:Receipt)=>join(r.run,'diagnostics-'+r.token);
export const diagnosticStagePrefix=(r:Receipt)=>'.nts-diagnostics-'+r.token+'-';
export function diagnosticShape(value:Diagnostics|undefined,path:string):boolean{
  return Boolean(value&&typeof value==='object'&&!Array.isArray(value)&&value.path===path&&typeof value.capped==='boolean'&&
    [value.bytes,value.files,value.cap_bytes,value.cap_files].every(n=>Number.isSafeInteger(n)&&n>=0)&&
    value.bytes<=value.cap_bytes&&value.files<=value.cap_files&&value.cap_bytes<=RUN_DIAGNOSTIC_BYTES&&value.cap_files<=RUN_DIAGNOSTIC_FILES);
}
export function readReceipt(file:string,token?:string):Receipt{
  const s=lstatSync(file);
  if(!s.isFile()||s.isSymbolicLink()||s.uid!==process.getuid?.()||s.nlink!==1)throw Error('run temporary receipt is not an owned regular file: '+file);
  const r=JSON.parse(readFileSync(file,'utf8')) as Receipt;assertStateVersion(r,1,file);
  if(!r||typeof r!=='object'||Array.isArray(r)||r.version!==1||!uuid(r.token)||token!==undefined&&r.token!==token||
    basename(file)!=='temporary-owner-'+r.token+'.json'||r.run!==dirname(file)||r.parent?.path!==r.run||r.temporary?.path!==join(r.run,'tmp')||!processBirth(r.owner)||
    r.temporary.creation?.token!==r.token||r.temporary.creation.parentDev!==r.parent.dev||r.temporary.creation.parentIno!==r.parent.ino||
    typeof r.unit!=='string'||!/^[a-zA-Z0-9_.:@-]+\.(?:service|scope)$/.test(r.unit)||
    typeof r.invocation!=='string'||!INVOCATION.test(r.invocation)||
    r.placement!==undefined&&!validTemporaryPlacement(r.placement,r.unit)||r.backstop!==`nts-tmp${r.token.replaceAll('-','')}.service`)
    throw Error('invalid run temporary identity/token: '+file);
  if(r.closed!==undefined&&(!r.closed||typeof r.closed!=='object'||Array.isArray(r.closed)||r.closed.path!==r.temporary.path||r.closed.run!==r.run||
    !Number.isSafeInteger(r.closed.bytes)||r.closed.bytes<0||!['removed after green','removed after red','already absent'].includes(r.closed.state)))
    throw Error('invalid closed run temporary identity: '+file);
  if(r.bindings!==undefined&&(!Array.isArray(r.bindings)||r.bindings.some(row=>!validBinding(row))||
    new Set(r.bindings.map(row=>row.unit)).size!==r.bindings.length))throw Error('invalid run temporary launch bindings: '+file);
  if(r.diagnostics!==undefined){
    const d=r.diagnostics;assertStateVersion(d,1,file+' diagnostics');
    if(!d||typeof d!=='object'||Array.isArray(d)||d.version!==1||typeof d.stage!=='string'||dirname(d.stage)!==r.temporary.path||
      !basename(d.stage).startsWith(diagnosticStagePrefix(r))||d.directory?.path!==d.stage||d.directory.dev!==r.temporary.dev||d.directory.uid!==r.parent.uid||
      !Number.isSafeInteger(d.directory.ino)||d.directory.ino<=0||typeof d.manifest_sha256!=='string'||!/^[a-f0-9]{64}$/.test(d.manifest_sha256)||
      !diagnosticShape(d.result,diagnosticPath(r)))throw Error('invalid diagnostic publication identity: '+file);
  }
  sameParent(r);return r;
}
export function sameTemporary(r:Receipt,home:string):void{
  sameParent(r);assertRunTemporary(r.temporary,home);
  const file=join(r.temporary.path,TOKEN),s=lstatSync(file);
  if(!s.isFile()||s.isSymbolicLink()||s.nlink!==1||s.uid!==r.parent.uid||readFileSync(file,'utf8')!==r.token)throw Error('run temporary token changed: '+r.run);
}
function validBinding(row:Partial<LaunchBinding>):row is LaunchBinding{
  return Boolean(row&&typeof row.unit==='string'&&unitName.test(row.unit)&&typeof row.boundTo==='string'&&unitName.test(row.boundTo)&&
    row.unit!==row.boundTo&&(row.slice===undefined||typeof row.slice==='string'&&sliceName.test(row.slice)));
}
const insideSlice=(root:string,slice:string)=>slice===root||slice.startsWith(root.slice(0,-6)+'-');

/** Before scope entry, publish where the cwd, TMPDIR or descriptors can go.
 * The invoking and payload environments can hold different lifetimes. A
 * nested scratch directory can also borrow its enclosing run's lifetime.
 * A prepared tree without an armed receipt still uses the general guard.
 * Once armed, a missing or closed receipt cannot authorize another launch.
 * Descendants of an owned slice are already covered by its registration. */
export function registerRunTemporaryLaunch(unit:string,boundTo:string|undefined,{slice,env}:{slice?:string;env?:NodeJS.ProcessEnv}={},launcher=process.env):boolean{
  const seen=new Set<string>();
  const binding={unit,boundTo,...(slice===undefined?{}:{slice})};
  let carriesTemporary=false;
  for(const source of [launcher,env]){
    const raw=source?.[ENVIRONMENT_CONTEXT];
    if(!raw)continue;
    const {temporary}=JSON.parse(raw) as Context;
    for(let owned:RunTemporary|undefined=temporary;owned;owned=owned.enclosing){
      const creation=owned.creation;
      if(!creation)continue;
      if(!uuid(creation.token))throw Error('invalid run temporary launch token: '+owned.path);
      const file=join(owned.parent,'temporary-owner-'+creation.token+'.json');
      if(seen.has(file))continue;
      seen.add(file);
      if(!lstatSync(file,{throwIfNoEntry:false})&&!lstatSync(join(owned.path,TOKEN),{throwIfNoEntry:false}))continue;
      const unlock=lockStateFile(file);if(!unlock)throw Error('run temporary launch receipt stayed locked: '+file);
      try{
        const r=readReceipt(file,creation.token),home=hostEnvironment(source).HOME!;
        if(r.closed)throw Error('run temporary is closed before launch: '+r.run);
        sameTemporary(r,home);
        if(r.temporary.dev!==owned.dev||r.temporary.ino!==owned.ino||r.temporary.path!==owned.path)
          throw Error('run temporary launch handoff changed: '+file);
        carriesTemporary=true;
        const destination=slice??(unit.endsWith('.slice')?unit:undefined);
        if(destination&&(r.placement?.slice&&insideSlice(r.placement.slice.unit,destination)||
          r.bindings?.some(row=>row.unit.endsWith('.slice')&&insideSlice(row.unit,destination)&&row.unit!==unit)))continue;
        if(!validBinding(binding))throw Error('run temporary launch lacks a bound unit: '+unit);
        const prior=r.bindings?.find(row=>row.unit===unit);
        if(prior){
          if(prior.boundTo!==binding.boundTo||prior.slice!==binding.slice)throw Error('run temporary launch binding changed: '+unit);
        }else durableRecord(file,{...r,bindings:[...r.bindings??[],binding]});
      }finally{unlock();}
    }
  }
  return carriesTemporary;
}
/** Scope options and their receipt are one handoff. */
export function temporaryScopeBinding(unit:string,boundTo:string|undefined,options?:{slice?:string;env?:NodeJS.ProcessEnv;onlyWithTemporary?:boolean}):string[]{
  const carriesTemporary=registerRunTemporaryLaunch(unit,boundTo,options);
  return boundTo&&(carriesTemporary||!options?.onlyWithTemporary)?[`--property=BindsTo=${boundTo}`,`--property=After=${boundTo}`]:[];
}
