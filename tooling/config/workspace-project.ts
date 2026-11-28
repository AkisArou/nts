// The audit builds its declared project in private storage. Project discovery
// and staging use the same reader owner as the gate's other consumers.
import {mkdirSync,mkdtempSync,realpathSync,rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {isAbsolute,join,relative,resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {copyModuleClosure} from '../gate/module-closure-fixture.ts';
import type {InputEntry,ProjectConfig} from '../gate/reader-inputs/main.ts';

type WorkspaceProject={root:string;project:string};
type WorkspaceStorage={
  home:()=>string;
  requestedTemporary:()=>string|undefined;
  create:(parent:string)=>string;
  realpath:(path:string)=>string;
  stage:(inputs:readonly InputEntry[],root:string,source:string)=>void;
  remove:(temporary:string)=>void;
};
const localStorage:WorkspaceStorage={
  home:homedir,
  requestedTemporary:()=>process.env.TMPDIR,
  create(parent){
    mkdirSync(parent,{recursive:true});
    return mkdtempSync(join(parent,'workspace-'));
  },
  realpath:realpathSync,
  stage:(inputs,root,source)=>{copyModuleClosure(inputs,root,{sourceRoot:source});},
  remove:temporary=>rmSync(temporary,{recursive:true,force:true}),
};

/** Keep the private tree alive through the consumer, including an async one. */
export async function withWorkspaceProject<T>(project:ProjectConfig,inputs:readonly InputEntry[],sourceRoot:string,operation:(workspace:WorkspaceProject)=>T|Promise<T>,storage=localStorage):Promise<T>{
  const namespaces=inputs.filter(input=>{
    if(typeof input==='string'||input.kind!=='members'||input.data!==true)return false;
    const request=relative(fileURLToPath(input.url),fileURLToPath(project.url));
    return !!request&&request!=='..'&&!request.startsWith('../')&&!isAbsolute(request);
  });
  if(namespaces.length!==1)
    throw new Error('config project requires its declared workspace data namespace');
  const home=storage.home(),cache=join(home,'.cache'),requestedTemporary=storage.requestedTemporary();
  const requested=requestedTemporary?resolve(requestedTemporary):undefined;
  const within=requested===undefined?undefined:relative(cache,requested);
  const parent=requested&&within&&!isAbsolute(within)&&within!=='..'&&!within.startsWith('../')
    ?requested:join(cache,'nts-config-audit');
  const temporary=storage.create(parent),root=join(temporary,'source');
  let result:T|undefined,failed=false,primary:unknown;
  try{
    const source=storage.realpath(sourceRoot);
    // The compiler will observe its new private namespace. Copy the audit's
    // declared current tracked bytes, including working edits, rather than
    // replaying source-Program directory answers into a different filesystem.
    storage.stage(inputs,root,source);
    result=await operation({root,project:join(root,relative(source,fileURLToPath(project.url)))});
  }catch(error){failed=true;primary=error;}
  try{storage.remove(temporary);}
  catch(error){
    if(failed)throw new AggregateError([primary,error],'config workspace and cleanup failed',{cause:primary});
    throw error;
  }
  if(failed)throw primary;
  return result!;
}
