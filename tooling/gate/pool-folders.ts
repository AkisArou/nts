// Where the pool's trees are. The pool's home, ~/.cache/nts-pool, holds its
// records (locks, presence, trash) and trees 1 to 100. A machine with a second
// disk names a folder there in the home's `new-trees` file. A new tree goes to
// the disk with more room above its floor (pool.ts); those in that folder are
// numbered from 101, so a number says where its tree is. A
// tree never moves: a task's worker finds it again by its path.
import {existsSync,readFileSync} from 'node:fs';
import {homedir} from 'node:os';
import {basename,dirname,isAbsolute,join,resolve} from 'node:path';

export type PoolFolders={dir:string;
  /** The folder on a second disk, when the home names one. */
  added?:string};
export const POOL_HOME=join(homedir(),'.cache/nts-pool');
/** The home's file that names `added`: one absolute path. */
export const NEW_TREES='new-trees';
/** The added folder's first number. */
export const ADDED_FROM=101;

/** The folders of the pool at `dir`. A named folder that is not there, its disk unmounted, fails by name. */
export function poolAt(dir:string):PoolFolders{
  dir=resolve(dir);
  const file=join(dir,NEW_TREES);
  let added:string;
  try{added=readFileSync(file,'utf8').trim();}
  catch(error){if((error as NodeJS.ErrnoException).code==='ENOENT')return {dir};throw error;}
  if(!isAbsolute(added)||resolve(added)!==added||added===dir)throw Error(`${file} names no other folder by its absolute path: ${added}`);
  if(!existsSync(added))throw Error(`${file} names ${added}, which is not there: is its disk mounted?`);
  return {dir,added};
}
export const poolFolders=({dir,added}:PoolFolders):string[]=>added===undefined?[dir]:[dir,added];
/** Tree `name`'s path. */
export const treePath=({dir,added}:PoolFolders,name:string):string=>join(added!==undefined&&Number(name)>=ADDED_FROM?added:dir,name);
/** Whether `path` is a tree of this account's pool. */
export const isPoolTree=(path:string):boolean=>treeName(poolAt(POOL_HOME),path)!==null;
/** The number of the pool tree at `path`, or null when it is no tree of the pool. */
export function treeName(pool:PoolFolders,path:string):string|null{
  path=resolve(path);
  const name=basename(path);
  return /^[1-9][0-9]*$/.test(name)&&poolFolders(pool).includes(dirname(path))&&treePath(pool,name)===path?name:null;
}
