// The pinned compiler owns config matching. A replay parses only the config;
// it constructs no Program and keeps no result across validation calls.
import {createRequire} from 'node:module';
import {existsSync} from 'node:fs';
import {basename,dirname,isAbsolute,join,relative,resolve,sep} from 'node:path';
import {OracleFilesystem} from '../differential/oracle-filesystem.ts';
import {prepareGeneratedProject,type GeneratedInclude} from './generated-project.ts';
import type {MetadataChange} from './reader-metadata.ts';
import {committedProjectPaths} from './committed-project-paths.ts';

export type ProjectRequest={kind:'config';path:string}|{kind:'generated';path:string;directory:string;include:GeneratedInclude};
export type ProjectMatch={request:ProjectRequest;files:string[]};
type ProjectProjection={changes:readonly MetadataChange[];readAdded:(path:string)=>string};

function local(value:unknown,purpose:string,empty=false):string{
  if(typeof value!=='string'||(!empty&&!value)||/[\\\x00-\x1f]/.test(value)||isAbsolute(value)
    ||value!==''&&value.split('/').some(part=>!part||part==='.'||part==='..'))throw Error('invalid project discovery '+purpose);
  return value;
}
/** Decoding a query never acquires a compiler or reads its claimed paths. */
export function projectRequest(value:unknown):ProjectRequest{
  if(!value||typeof value!=='object'||Array.isArray(value))throw Error('project discovery request is not an object');
  const row=value as Record<string,unknown>,fields=row.kind==='config'?['kind','path']:row.kind==='generated'?['kind','path','directory','include']:[];
  if(!fields.length||Object.keys(row).sort().join()!==fields.sort().join())throw Error('invalid project discovery request fields');
  const path=local(row.path,'config path');
  if(row.kind==='config')return {kind:'config',path};
  if(row.include!=='directory'&&row.include!=='typescript-tree')throw Error('invalid project discovery include recipe');
  return {kind:'generated',path,directory:local(row.directory,'directory',true),include:row.include};
}

export function projectMatch(source:string,request:ProjectRequest,files:readonly string[]):ProjectMatch{
  const query=projectRequest(request),seen=new Set<string>();
  const paths=files.map(file=>{
    const path=relative(source,file).split(sep).join('/');local(path,'matched file');
    if(resolve(source,path)!==file||seen.has(path))throw Error('invalid or duplicate project discovery match: '+file);
    seen.add(path);return path;
  });
  return {request:query,files:paths};
}

/** Present the structural edits to the native config matcher. Unchanged paths
 * keep their pinned filesystem answers; new file bytes come from the diff's tip. */
function projectOverlay(source:string,changes:readonly MetadataChange[]){
  const root=resolve(source);
  const added=new Map<string,string>(),removed=new Set<string>();
  const directories=new Map<string,{files:Set<string>;directories:Set<string>}>();
  for(const change of changes){
    const name=local(change.path,'project change'),path=resolve(root,name);
    if(change.deleted)removed.add(path);
    if(!change.added)continue;
    added.set(path,name);
    for(let child=path;child!==root;child=dirname(child)){
      const parent=dirname(child),children=directories.get(parent)??{files:new Set<string>(),directories:new Set<string>()};
      (child===path?children.files:children.directories).add(basename(child));
      directories.set(parent,children);
    }
  }
  const kind=(path:string)=>added.has(path)?'file':directories.has(path)?'directory':removed.has(path)?'removed':undefined;
  return {added,kind,entries(path:string,fs:OracleFilesystem){
    const own=kind(path),base=own==='file'||own==='removed'?{files:[],directories:[]}:fs.getAccessibleEntries(path);
    const children=directories.get(path);
    const merge=(names:string[],newNames:Set<string>|undefined,type:'file'|'directory')=>{
      const kept=names.filter(name=>{const over=kind(join(path,name));return over===undefined||over===type;});
      return [...new Set([...kept,...newNames??[]])].sort();
    };
    return {files:merge(base.files,children?.files,'file'),directories:merge(base.directories,children?.directories,'directory')};
  }};
}

/** One lazily acquired, explicitly closed SDK session for a validation. Every
 * read owns a fresh filesystem capture and an actual native config parse. */
export function projectDiscoveryOwner(source:string,generatedTemporaryParent?:string,projection?:ProjectProjection){
  const require=createRequire(import.meta.url);
  const overlay=projection&&projectOverlay(source,projection.changes);
  let api:import('typescript/sync').API|undefined,filesystem:OracleFilesystem|undefined,closed=false;
  const state=()=>{if(!filesystem)throw Error('project discovery has no active filesystem transaction');return filesystem;};
  const acquire=()=>{
    if(api)return api;
    const {API}=require('typescript/sync') as typeof import('typescript/sync'),{serverFS}=require('typescript/fs') as typeof import('typescript/fs');
    return api=new API({cwd:source,fs:{
      directoryExists:path=>{const kind=overlay?.kind(path);return kind===undefined?state().directoryExists(path):kind==='directory';},
      fileExists:path=>{const kind=overlay?.kind(path);return kind===undefined?state().fileExists(path):kind==='file';},
      getAccessibleEntries:path=>({...(overlay?overlay.entries(path,state()):state().getAccessibleEntries(path)),symlinks:undefined}),
      realpath:path=>overlay?.kind(path)!==undefined?path:state().realpath(path),
      stat:path=>{const kind=overlay?.kind(path);return kind===undefined?state().stat(path):kind==='removed'?undefined:serverFS.fakeStat;},
      readFile:path=>{
        const added=overlay?.added.get(path);
        if(added!==undefined)return projection!.readAdded(added);
        return overlay?.kind(path)===undefined?state().readFile(path)??undefined:undefined;
      },
      writeFile:serverFS.error,removeFile:serverFS.error}});
  };
  return {read(value:ProjectRequest):ProjectMatch{
    if(closed||filesystem)throw Error('project discovery owner is closed or already reading');
    const request=projectRequest(value);filesystem=new OracleFilesystem();
    let generated:ReturnType<typeof prepareGeneratedProject>|undefined,primary:unknown;
    try{
      if(request.kind==='generated')generated=prepareGeneratedProject({source,extends:request.path,directory:request.directory,include:request.include,parent:generatedTemporaryParent});
      const parsed=acquire().parseConfigFile(generated?.config??resolve(source,request.path));
      const errors=projection?parsed.errors.filter(error=>error.code!==18003):parsed.errors;
      if(errors.length)throw Error('project discovery config cannot be parsed: '+request.path+'\n'+errors.map(error=>'TS'+error.code+': '+error.text).join('\n'));
      return projectMatch(source,request,parsed.fileNames);
    }catch(error){primary=error;throw error;}
    finally{
      filesystem=undefined;
      try{generated?.close();}catch(cleanup){if(primary!==undefined)throw new AggregateError([primary,cleanup],'project discovery and generated config cleanup failed');throw cleanup;}
    }
  },close(){
    if(filesystem)throw Error('project discovery cannot close an active read');
    if(closed)return;closed=true;api?.close();
  }};
}

/** Changed members of the pinned project population, independent of the
 * controller's checkout. Existing project roots own deletions; the native
 * matcher decides whether the committed additions are roots. */
export function changedProjectMember(source:string,projects:readonly ProjectMatch[],changes:readonly MetadataChange[],readAdded:ProjectProjection['readAdded']):string|undefined{
  if(!projects.length)return undefined;
  const removed=new Set(changes.filter(change=>change.deleted).map(change=>change.path));
  const deleted=projects.flatMap(row=>row.files).find(path=>removed.has(path));
  if(deleted)return deleted;
  const added=new Set(changes.filter(change=>change.added).map(change=>change.path));
  if(!added.size)return undefined;
  const owner=projectDiscoveryOwner(source,undefined,{changes,readAdded});
  const requests=new Map(projects.map(row=>[JSON.stringify(row.request),row.request]));
  try{
    for(const request of requests.values()){
      const path=owner.read(request).files.find(file=>added.has(file));
      if(path)return path;
    }
  }finally{owner.close();}
  return undefined;
}

/** A post-change Program cannot query a root that disappeared. Replay its
 * request at the committed base and attribute removed matches to the deleted
 * paths, never to a raw directory listing or an unrelated dirty path. */
export function removedProjectMatches<R extends ProjectMatch>(source:string,rows:Iterable<R>,changes:readonly MetadataChange[],revision:string):Map<R,string[]>{
  if(!changes.some(change=>change.deleted))return new Map();
  return withRemovedProjectMatches(source,revision,ask=>ask(rows,changes));
}

type RemovedProjectMatches=<R extends ProjectMatch>(rows:Iterable<R>,changes:readonly MetadataChange[])=>Map<R,string[]>;

/** Reuse the committed matches and source identities across independent
 * questions. A query only contributes subjects from its own deletions. */
export function withRemovedProjectMatches<T>(source:string,revision:string,operation:(ask:RemovedProjectMatches)=>T):T{
  const owner=projectDiscoveryOwner(source),queries=new Map<string,ProjectMatch>(),paths=committedProjectPaths({tree:source,revision});
  try{return operation(function ask<R extends ProjectMatch>(rows:Iterable<R>,changes:readonly MetadataChange[]):Map<R,string[]>{
    const deleted=changes.filter(change=>change.deleted),affected=new Map<R,string[]>();
    if(!deleted.length)return affected;
    for(const row of rows){
      // A newly declared config is already an exact byte input of its reader.
      // A generated directory the committed base proves absent owns no matches.
      const key=JSON.stringify(row.request);
      let before=queries.get(key);
      if(!before){
        if(!existsSync(resolve(source,row.request.path)))continue;
        if(row.request.kind==='generated'&&paths.provenAbsent(row.request.directory))continue;
        before=owner.read(row.request);
        queries.set(key,before);
      }
      const current=new Set(row.files),subjects=new Set<string>();
      const under=(path:string,file:string)=>file===path||file.startsWith(path+'/');
      for(const file of before.files){
        // A retargeted alias can retain a logical filename while replacing its
        // physical source. Resolve such names at the base, independently of tip
        // aliases or unrelated working dirt. Unchanged non-alias SDK roots need
        // no repository identity.
        if(current.has(file)&&!deleted.some(change=>under(change.path,file))&&!paths.hasAlias(file))continue;
        const names=paths.identity(file);
        for(const change of deleted)if(names.some(name=>under(change.path,name)))subjects.add(change.path);
      }
      if(subjects.size)affected.set(row,[...subjects]);
    }
    return affected;
  });}finally{owner.close();}
}
