import {closeSync,fstatSync,openSync,readdirSync,readFileSync,readSync,renameSync,unlinkSync,writeFileSync} from 'node:fs';
import {isAbsolute,join} from 'node:path';
import {UserBusUnreachableError,UserManagerSignalError,type UserManagerError} from './host-state.ts';

export const HOST_STATE_GRANT_FD=3;
const GRANT_FORMAT='nts-test-host-state-grant-v1';
const MAX_GRANT_BYTES=16*1024;
export type HostStateGrant={directory:string;nonce:string;parent:number};
const CLAIM='claim',PENDING='pending',RECEIPT='receipt',DUPLICATE='duplicate';
let grant:HostStateGrant|undefined;

/** Opens the grant for the direct child while leaving its receipt directory empty. */
export function openHostStateGrant(value:HostStateGrant):number{
  const path=join(value.directory,'grant');
  writeFileSync(path,JSON.stringify({format:GRANT_FORMAT,...value}),{flag:'wx',mode:0o600});
  const fd=openSync(path,'r');
  try{
    unlinkSync(path);
    return fd;
  }catch(error){
    closeSync(fd);
    throw error;
  }
}

/** Probe only anonymous regular files, with a bounded positional read so other descriptors stay intact. */
function inheritedGrant(fd:number):HostStateGrant|undefined{
  try{
    const info=fstatSync(fd);
    if(!info.isFile()||info.nlink!==0||info.size===0||info.size>MAX_GRANT_BYTES)return;
    const bytes=Buffer.alloc(info.size);
    if(readSync(fd,bytes,0,bytes.length,0)!==bytes.length)return;
    const value=JSON.parse(bytes.toString('utf8')) as Partial<HostStateGrant & {format:string}>|null;
    if(value?.format!==GRANT_FORMAT||typeof value.directory!=='string'||!isAbsolute(value.directory)
      ||typeof value.nonce!=='string'||!value.nonce||typeof value.parent!=='number'||!Number.isSafeInteger(value.parent)||value.parent<=0)return;
    return {directory:value.directory,nonce:value.nonce,parent:value.parent};
  }catch{
    // An absent descriptor or another caller's descriptor is ordinary command entry.
    return;
  }
}

/** Whether this process was handed a grant: still on its descriptor, or already taken by its command entry. */
export function hostStateGrantHanded():boolean{
  return grant!==undefined||inheritedGrant(HOST_STATE_GRANT_FD)!==undefined;
}

/** The real command entry consumes its descriptor before running its body. */
export function takeHostStateGrant():void{
  const value=inheritedGrant(HOST_STATE_GRANT_FD);
  if(!value)return;
  closeSync(HOST_STATE_GRANT_FD);
  if(value.parent===process.ppid)grant=value;
}

export function publishUserManagerFault(error:UserManagerError):void{
  const fault=error instanceof UserBusUnreachableError?'bus':error instanceof UserManagerSignalError?'signal':undefined;
  if(!fault)throw Error('test host-state receipt requires a classified user-manager error');
  if(!grant)return;
  const {directory,nonce}=grant;
  try{writeFileSync(join(directory,CLAIM),'',{flag:'wx'});}
  catch(error){
    if((error as NodeJS.ErrnoException).code!=='EEXIST')throw error;
    writeFileSync(join(directory,DUPLICATE),'');
    throw Error('duplicate test host-state receipt');
  }
  writeFileSync(join(directory,PENDING),JSON.stringify({nonce,kind:error.kind,reason:error.message,phase:error.phase,fault})+'\n',{flag:'wx'});
  renameSync(join(directory,PENDING),join(directory,RECEIPT));
}

export function readUserManagerFault({directory,nonce}:HostStateGrant,status:number|null):UserManagerError|undefined{
  const files=readdirSync(directory).sort();
  if(!files.length)return;
  if(files.includes(DUPLICATE))throw Error('duplicate test host-state receipt');
  if(files.length!==2||files[0]!==CLAIM||files[1]!==RECEIPT)throw Error('invalid test host-state receipt files');
  const row=JSON.parse(readFileSync(join(directory,RECEIPT),'utf8')) as {
    nonce?:unknown;kind?:unknown;reason?:unknown;phase?:unknown;fault?:unknown;
  }|null;
  if(!row||row.nonce!==nonce)throw Error('test host-state receipt nonce mismatch');
  if(row.kind!=='user-manager'||typeof row.reason!=='string'||!row.reason
    ||row.phase!=='tooling-setup'&&row.phase!=='tooling-cleanup'||row.fault!=='bus'&&row.fault!=='signal')
    throw Error('invalid test host-state receipt');
  if(status===null||status===0)throw Error('test host-state receipt requires a non-zero child exit status');
  return row.fault==='bus'?new UserBusUnreachableError(row.phase,row.reason):new UserManagerSignalError(row.phase,row.reason);
}
