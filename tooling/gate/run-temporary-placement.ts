// The user manager names the exact cgroups that can receive run scratch.
import {basename,dirname} from 'node:path';
import {processCgroup} from '../landing/tree-users.ts';
import {rankHierarchySlice} from './scopes/bound-slice.ts';
import {USER_MANAGER_PROBE_MS,UserBusUnreachableError,userManager,userManagerFailure,type UserManagerPhase,type UserManagerSpawn} from './user-manager.ts';

type SlicePlacement={unit:string;group:string;invocation:string};
export type TemporaryPlacement={group:string;slice?:SlicePlacement};
export type TemporaryUnit={
  load:string;state:string;group:string;slice:string;invocation:string;bindsTo:string[];boundBy:string[];after:string[];
};
export type TemporaryManager=(unit:string)=>TemporaryUnit;
export const INVOCATION=/^[a-f0-9]{32}$/;
const SLICE=/^[a-zA-Z0-9_:.-]+\.slice$/;
const UNIT=/^[a-zA-Z0-9_.:@-]+\.(?:slice|service|scope)$/;
const under=(root:string,path:string)=>path===root||path.startsWith(root+'/');
const exactGroup=(group:unknown,unit:string):group is string=>
  typeof group==='string'&&group.startsWith('/')&&basename(group)===unit&&
  group.slice(1).split('/').every(part=>part!==''&&part!=='.'&&part!=='..'&&!/[\n\0]/.test(part));

export function validTemporaryPlacement(value:TemporaryPlacement,unit:string):boolean{
  return Boolean(value&&exactGroup(value.group,unit)&&(value.slice===undefined||
    value.slice&&SLICE.test(value.slice.unit)&&!rankHierarchySlice(value.slice.unit)&&
    exactGroup(value.slice.group,value.slice.unit)&&dirname(value.group)===value.slice.group&&
    INVOCATION.test(value.slice.invocation)));
}

const properties=['Id','LoadState','ActiveState','ControlGroup','Slice','InvocationID','BindsTo','BoundBy','After'] as const;
export function observeTemporaryUnit(unit:string,phase:UserManagerPhase='tooling-setup',spawn?:UserManagerSpawn):TemporaryUnit{
  if(!UNIT.test(unit))throw Error('invalid run temporary unit: '+unit);
  const result=userManager('systemctl',['show','--all',unit,...properties.map(name=>'--property='+name)],{phase,timeoutMs:USER_MANAGER_PROBE_MS},spawn);
  if((result.error as NodeJS.ErrnoException|undefined)?.code==='ETIMEDOUT')
    throw new UserBusUnreachableError(phase,`run temporary placement ${unit}: systemd user manager did not answer within ${USER_MANAGER_PROBE_MS} ms`,{cause:result.error});
  if(result.error||result.status!==0)throw Error('run temporary placement '+unit+': '+userManagerFailure(result));
  const rows=new Map(result.stdout.trimEnd().split('\n').map(line=>{
    const at=line.indexOf('=');return [line.slice(0,at),line.slice(at+1)] as const;
  }));
  const get=(name:typeof properties[number])=>{
    const value=rows.get(name);
    if(value===undefined)throw Error('run temporary placement '+unit+' lacks '+name);
    return value;
  };
  const words=(name:'BindsTo'|'BoundBy'|'After')=>get(name).split(/\s+/).filter(Boolean);
  if(get('Id')!==unit)throw Error('run temporary placement unit changed: '+unit);
  return {load:get('LoadState'),state:get('ActiveState'),group:get('ControlGroup'),slice:get('Slice'),
    invocation:get('InvocationID'),bindsTo:words('BindsTo'),boundBy:words('BoundBy'),after:words('After')};
}

/** The shared rank, app and user-manager slices supply placement only.
 * A slice that has its own lifecycle is evidence when it is this unit's
 * exact manager-reported parent and is held by an ordered binding. */
export function acquireTemporaryPlacement(unit:string,owner:TemporaryUnit,member:string,manager:TemporaryManager=observeTemporaryUnit):TemporaryPlacement{
  if(owner.load!=='loaded'||!INVOCATION.test(owner.invocation)||!exactGroup(owner.group,unit)||!under(owner.group,member))
    throw Error('run temporary owner has no exact cgroup placement: '+unit);
  const placement:TemporaryPlacement={group:owner.group};
  if(owner.slice){
    if(!SLICE.test(owner.slice)||owner.slice!=='-.slice'&&basename(dirname(owner.group))!==owner.slice)
      throw Error('run temporary owner slice differs from its cgroup: '+unit);
    if(owner.slice.slice(0,-6).includes('-')&&!rankHierarchySlice(owner.slice)){
      const slice=manager(owner.slice);
      if(slice.load!=='loaded'||slice.group!==dirname(owner.group)||!INVOCATION.test(slice.invocation))
        throw Error('run temporary owner slice has no exact placement: '+owner.slice);
      if(slice.bindsTo.some(bound=>slice.after.includes(bound)))placement.slice={unit:owner.slice,group:slice.group,invocation:slice.invocation};
    }
  }
  return placement;
}

export function temporaryOwnerGroup(pid:number):string{
  return /^0::(\/[^\n]+)\n?$/.exec(processCgroup(pid))?.[1]??'';
}
