// Shared mutable state is read and published under the same file lock. This is
// the history owner's existing flock protocol, also used by durable records.
import {mkdirSync} from 'node:fs';
import {dirname,resolve} from 'node:path';
import {assertStateVersion,assertWritableState} from './state-version.ts';
import {durableRecord} from './durable-record.ts';
import {FILE_LOCK_WAIT_SECONDS,fileLockDeadline,lockFileSync} from '../differential/file-lock.ts';

export const STATE_LOCK_WAIT_SECONDS=FILE_LOCK_WAIT_SECONDS;
export function lockStateFile(file:string):(()=>void)|null{
  return lockFileSync(`${file}.lock`,file,fileLockDeadline(),true)?.release??null;
}
// Reentry is synchronous: one owner operation can call another without
// reopening the same flock against itself (for example queue withdrawal).
const held=new Set<string>();
export function withStateLock<T>(key:string,write:()=>T):T{
  const file=resolve(key);if(held.has(file))return write();
  mkdirSync(dirname(file),{recursive:true});
  const unlock=lockStateFile(file);if(!unlock)throw Error(`${file} stayed locked for ${STATE_LOCK_WAIT_SECONDS} s`);
  held.add(file);try{return write();}finally{held.delete(file);unlock();}
}
export function withStateWrite<T>(file:string,supported:number,write:()=>T,lock=file):T{
  return withStateLock(lock,()=>{assertWritableState(file,supported);return write();});
}
export function versionedRecord(file:string,supported:number,value:unknown,lock=file):void{
  withStateWrite(file,supported,()=>{assertStateVersion(value,supported,file);durableRecord(file,value);},lock);
}
