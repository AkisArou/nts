// Accepted-main blobs are independent of candidate-tree bytes. Keep their
// addresses private: callers can only ask this owner to read that revision.
import {spawnSync} from 'node:child_process';
import {isAbsolute,relative,sep} from 'node:path';
import {fileURLToPath} from 'node:url';
import {gitArguments} from './git-arguments/main.ts';
import {FIXED_AMBIENT,hostEnvironment} from './host-environment.ts';

declare const ACCEPTED_DATA:unique symbol;
export type AcceptedRevisionData={readonly [ACCEPTED_DATA]:true};
export type RevisionContent=string|{error:string};
/** Whole blobs under a declared directory whose content matches a pattern. */
export type RevisionFiles={path:string;text:string}[]|{error:string};
/** Each match of a pattern under a declared directory, where it stands. */
export type RevisionMatches={path:string;line:number;match:string}[]|{error:string};
declare const ACCEPTED_REVISION:unique symbol;
export type AcceptedRevision={readonly [ACCEPTED_REVISION]:true;readonly revision:string;
  show(descriptor:AcceptedRevisionData):RevisionContent;grep(descriptor:AcceptedRevisionData,pattern:string):RevisionContent;
  files(descriptor:AcceptedRevisionData,pattern:string):RevisionFiles;
  /** One blob at a path relative to a declared directory; a path that leaves it is refused. */
  within(descriptor:AcceptedRevisionData,path:string):RevisionContent;
  /** `git ls-tree -r --full-tree` of paths relative to a declared directory: modes, blob ids and paths, no bytes. */
  listing(descriptor:AcceptedRevisionData,paths:readonly string[]):RevisionContent;
  matches(descriptor:AcceptedRevisionData,pattern:string):RevisionMatches};
const paths=new WeakMap<AcceptedRevisionData,string>();
const root=fileURLToPath(new URL('../..',import.meta.url));
type GitObservation={stdout:string;stderr:string;status:number|null;error?:Error};
/** The root declaration is ''; Git names the whole tree from any cwd by :/. */
const pathspec=(path:string)=>path===''?':/':path;
type RevisionGit=(args:string[],maxBuffer?:number)=>GitObservation;
const revisionGit=(repo:string,env?:NodeJS.ProcessEnv):RevisionGit=>(args,maxBuffer)=>
  spawnSync('git',gitArguments(args),{cwd:repo,env,encoding:'utf8',maxBuffer});
export const ACCEPTED_BASE='NTS_GATE_ACCEPTED_BASE';

/** A standalone gate snapshots current main at entry, before running steps. */
export function standaloneAcceptedBase(repo:string,env:NodeJS.ProcessEnv):NodeJS.ProcessEnv{
  const main=acceptedRevision(repo,revisionGit(repo,{...hostEnvironment(env),...FIXED_AMBIENT}));
  return 'error' in main?{}:{[ACCEPTED_BASE]:main.revision};
}

/** No working-tree URL or path escapes this declaration/read owner. The
 * repository root itself declares the whole tree. */
export function acceptedRevisionData(url:URL):AcceptedRevisionData{
  const path=relative(root,fileURLToPath(url)).split(sep).join('/');
  if(isAbsolute(path)||path==='..'||path.startsWith('../'))throw Error('accepted revision data escapes repository');
  const descriptor=Object.freeze({}) as AcceptedRevisionData;
  paths.set(descriptor,path);return descriptor;
}

/** Capture accepted main here, never a caller's candidate commit. Every read
 * uses this immutable revision even if the repository's refs later move. */
export function acceptedRevision(repo:string,git=revisionGit(repo)):AcceptedRevision|{error:string}{
  const main=git(['rev-parse','--verify','refs/heads/main^{commit}']);
  const mainSha=main.stdout?.trim();
  if(main.error||main.status!==0||!mainSha||!/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(mainSha))
    return {error:main.error?.message||main.stderr?.trim()||'accepted main revision unavailable'};
  const read=(descriptor:AcceptedRevisionData,operation:'show'|'grep',pattern?:string):RevisionContent=>{
    const path=paths.get(descriptor);
    if(path===undefined)throw Error('accepted revision read requires its owned descriptor');
    const args=operation==='show'?['show',mainSha+':'+path]:
      ['grep','--no-color','--no-textconv','--no-line-number','--no-column','--no-heading','--no-break','-I','-h','-E',pattern!,mainSha,'--',pathspec(path)];
    const result=git(args,1<<26);
    if(result.error||result.status!==0&&!(operation==='grep'&&result.status===1))
      return {error:result.error?.message||result.stderr.trim()||'git '+operation+' exit '+result.status};
    return result.stdout;
  };
  // A reader that needs each blob's own context (a relative path beside the
  // citation that names its root) reads the matching blobs whole.
  const files=(descriptor:AcceptedRevisionData,pattern:string):RevisionFiles=>{
    const path=paths.get(descriptor);
    if(path===undefined)throw Error('accepted revision read requires its owned descriptor');
    const listed=git(['grep','--no-color','--no-textconv','-I','-l','-z','-E',pattern,mainSha,'--',pathspec(path)],1<<26);
    if(listed.error||listed.status!==0&&listed.status!==1)return {error:listed.error?.message||listed.stderr.trim()||'git grep exit '+listed.status};
    const found:{path:string;text:string}[]=[];
    for(const name of listed.stdout.split('\0').filter(Boolean)){
      if(!name.startsWith(mainSha+':'))return {error:'git grep named '+name+' outside '+mainSha};
      const file=name.slice(mainSha.length+1);
      const shown=git(['show',mainSha+':'+file],1<<28);
      if(shown.error||shown.status!==0)return {error:shown.error?.message||shown.stderr.trim()||'git show exit '+shown.status};
      found.push({path:file,text:shown.stdout});
    }
    return found.sort((a,b)=>a.path<b.path?-1:a.path>b.path?1:0);
  };
  const inside=(path:string,inner:string)=>{
    const parts=inner.split('/');
    return !inner||inner.startsWith('/')||parts.some(part=>part===''||part==='.'||part==='..')?undefined:(path?path+'/':'')+inner;
  };
  const within=(descriptor:AcceptedRevisionData,inner:string):RevisionContent=>{
    const path=paths.get(descriptor);
    if(path===undefined)throw Error('accepted revision read requires its owned descriptor');
    if(inside(path,inner)===undefined)return {error:`${inner} is not a path inside ${path}`};
    const shown=git(['show',mainSha+':'+(path?path+'/':'')+inner],1<<28);
    if(shown.error||shown.status!==0)return {error:shown.error?.message||shown.stderr.trim()||'git show exit '+shown.status};
    return shown.stdout;
  };
  const listing=(descriptor:AcceptedRevisionData,inner:readonly string[]):RevisionContent=>{
    const path=paths.get(descriptor);
    if(path===undefined)throw Error('accepted revision read requires its owned descriptor');
    const specs=inner.map(one=>inside(path,one));
    const outside=inner.find((_,at)=>specs[at]===undefined);
    if(outside!==undefined||!inner.length)return {error:`${outside??'no path'} is not a path inside ${path||'the repository'}`};
    const listed=git(['ls-tree','-r','--full-tree',mainSha,'--',...specs as string[]],1<<26);
    if(listed.error||listed.status!==0)return {error:listed.error?.message||listed.stderr.trim()||'git ls-tree exit '+listed.status};
    return listed.stdout;
  };
  const matches=(descriptor:AcceptedRevisionData,pattern:string):RevisionMatches=>{
    const path=paths.get(descriptor);
    if(path===undefined)throw Error('accepted revision read requires its owned descriptor');
    const result=git(['grep','--no-color','--no-textconv','-I','-n','-o','-z','-E',pattern,mainSha,'--',pathspec(path)],1<<30);
    if(result.error||result.status!==0&&result.status!==1)return {error:result.error?.message||result.stderr.trim()||'git grep exit '+result.status};
    const found:{path:string;line:number;match:string}[]=[];
    for(const row of result.stdout.split('\n')){
      if(!row)continue;
      const [name,line,match]=row.split('\0');
      if(!name?.startsWith(mainSha+':')||line===undefined||match===undefined)return {error:'git grep printed '+JSON.stringify(row.slice(0,200))};
      found.push({path:name.slice(mainSha.length+1),line:Number(line),match});
    }
    return found;
  };
  return Object.freeze({revision:mainSha,show:(descriptor:AcceptedRevisionData)=>read(descriptor,'show'),
    grep:(descriptor:AcceptedRevisionData,pattern:string)=>read(descriptor,'grep',pattern),files,within,listing,matches}) as AcceptedRevision;
}
