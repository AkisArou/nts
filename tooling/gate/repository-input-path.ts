import {lstatSync,readlinkSync} from 'node:fs';
import {join} from 'node:path';

export type RepositoryEntry={kind:'file'|'directory'|'other'}|{kind:'link';text:string};
export type RepositoryLookup=(path:string)=>RepositoryEntry|undefined;

export function workingRepositoryEntries(root:string):RepositoryLookup{
  return path=>{
    const file=join(root,path);
    const stat=lstatSync(file,{throwIfNoEntry:false});
    if(!stat)return undefined;
    if(stat.isSymbolicLink()){
      const bytes=readlinkSync(file,{encoding:'buffer'}),text=bytes.toString('utf8');
      if(!Buffer.from(text).equals(bytes))throw Error('non-UTF8 link target: '+path);
      return {kind:'link',text};
    }
    return {kind:stat.isFile()?'file':stat.isDirectory()?'directory':'other'};
  };
}

/** Follow relative components in filesystem order, retaining the link entries
 * as independent inputs. The caller supplies live or revision-owned entries. */
export function repositoryInputPath(spelling:string,lookup:RepositoryLookup){
  const links=new Map<string,string>(),directory:string[]=[];
  let parts=spelling.split('/'),followed=0,entry:RepositoryEntry|undefined={kind:'directory'};
  const fail=(reason:string)=>Error(spelling+': '+reason);
  if(!spelling||spelling.startsWith('/')||/[\x00-\x1f]/.test(spelling))throw fail('unsupported repository-relative path');
  while(parts.length){
    const part=parts.shift()!;
    if(!part||part==='.')continue;
    if(part==='..'){
      if(!directory.length)throw fail('path leaves the repository');
      directory.pop();entry={kind:'directory'};continue;
    }
    directory.push(part);
    const path=directory.join('/');
    entry=lookup(path);
    if(entry?.kind==='link'){
      if(++followed>40)throw fail('link traversal exceeds its bound at '+path);
      if(!entry.text||entry.text.startsWith('/')||/[\\\x00-\x1f]/.test(entry.text))
        throw fail('unsupported link target at '+path+': '+JSON.stringify(entry.text));
      links.set(path,entry.text);
      directory.pop();
      parts=[...entry.text.split('/'),...parts];
      entry={kind:'directory'};
    }else if(parts.length&&entry?.kind!=='directory'){
      if(!entry&&!links.size&&!parts.includes('..'))return {path:directory.concat(parts).filter(piece=>piece&&piece!=='.').join('/'),links,kind:undefined};
      throw fail('cannot traverse '+path);
    }
  }
  return {path:directory.join('/')||'.',links,kind:entry?.kind};
}
