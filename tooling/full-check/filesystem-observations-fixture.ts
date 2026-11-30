import assert from 'node:assert/strict';
import {basename,dirname,join,relative,resolve} from 'node:path';
import type {TestContext} from 'node:test';
import {descriptorLockHelper} from '../differential/file-lock.ts';
import {rejectLiveTestEffects} from '../gate/reject-live-test-effects.ts';

type Entry={kind:'file'|'directory'|'symlink';mode:number;inode:number;mtimeMs:number;bytes:Buffer;target?:string};
type Path=string|URL|Buffer|number;
export type ObservedCommand = (command:string,args:readonly string[],options:{
  stdio?:unknown[];cwd?:string;input?:string;env?:NodeJS.ProcessEnv;
})=>{status:number|null;signal:NodeJS.Signals|null;stdout:string;stderr:string;output?:readonly (string|null)[]};
const ROOT='/full-check-observations';
const FIXTURE_MTIME=Date.parse('2026-11-06T12:00:00Z');
const error=(code:string,path:string)=>Object.assign(Error(code+': '+path),{code});
const below=(path:string,root:string)=>path.startsWith(root==='/'?'/':root+'/')&&path!==root;

export function observeFilesystem(t:TestContext){
  const entries=new Map<string,Entry>(),descriptors=new Map<number,string>();
  const cursor=new Map<number,number>();
  const commands=new Map<string,ObservedCommand>();
  const absent=new Set<string>();
  const locks=new Set<number>();
  let nextInode=1,nextFd=10,nextTemporary=0;
  const fresh=(kind:Entry['kind'],mode:number):Entry=>({kind,mode,inode:nextInode++,mtimeMs:FIXTURE_MTIME,bytes:Buffer.alloc(0)});
  entries.set('/',fresh('directory',0o755));
  entries.set(ROOT,fresh('directory',0o755));
  const pathOf=(path:Path):string=>{
    if(typeof path==='number'){
      const name=descriptors.get(path);
      if(name===undefined)throw error('EBADF',String(path));
      return name;
    }
    assert.ok(typeof path==='string'||Buffer.isBuffer(path),'a live source asset cannot be opened by the filesystem fixture');
    const name=resolve(path.toString());
    assert.ok(name==='/'||name===ROOT||below(name,ROOT)||absent.has(name),'no filesystem observation owns '+name);
    return name;
  };
  const has=(path:Path)=>entries.has(pathOf(path));
  const physical=(path:Path)=>{
    const name=pathOf(path);
    if(!entries.has(name))throw error('ENOENT',name);
    return name;
  };
  const get=(path:Path)=>{
    const name=pathOf(path);
    const entry=entries.get(name);
    if(!entry)throw error('ENOENT',name);
    return entry;
  };
  const stat=(path:Path,options?:{throwIfNoEntry?:boolean;bigint?:boolean})=>{
    const name=pathOf(path),entry=entries.get(name);
    if(!entry&&options?.throwIfNoEntry===false)return undefined;
    const row=get(name),inode=options?.bigint?BigInt(row.inode):row.inode,dev=options?.bigint?1n:1;
    return {
      dev,ino:inode,uid:process.getuid?.(),mode:row.mode,size:row.bytes.length,blocks:Math.ceil(row.bytes.length/512),nlink:1,
      mtimeMs:row.mtimeMs,ctimeMs:row.mtimeMs,
      isFile:()=>row.kind==='file',isDirectory:()=>row.kind==='directory',isSymbolicLink:()=>row.kind==='symlink',
    };
  };
  const mkdir=(path:Path,options?:number|{recursive?:boolean;mode?:number}):void=>{
    const name=pathOf(path),recursive=typeof options==='object'&&options.recursive;
    if(entries.has(name)){
      if(recursive&&entries.get(name)!.kind==='directory')return;
      throw error('EEXIST',name);
    }
    if(recursive&&!entries.has(dirname(name)))mkdir(dirname(name),options);
    if(get(dirname(name)).kind!=='directory')throw error('ENOTDIR',dirname(name));
    entries.set(name,fresh('directory',(typeof options==='number'?options:options?.mode)??0o755));
  };
  const read=(path:Path,encoding?:string|{encoding?:string})=>{
    const entry=get(path);
    if(entry.kind!=='file')throw error('EISDIR',pathOf(path));
    const option=typeof encoding==='string'?encoding:encoding?.encoding;
    return option?entry.bytes.toString(option as BufferEncoding):Buffer.from(entry.bytes);
  };
  const write=(path:Path,data:string|Uint8Array,options?:{mode?:number})=>{
    const name=pathOf(path);
    const parent=get(dirname(name));
    if(!(parent.mode&0o200))throw error('EACCES',name);
    const entry=entries.get(name)??fresh('file',options?.mode??0o644);
    if(entry.kind!=='file')throw error('EISDIR',name);
    entry.bytes=Buffer.from(data);
    entries.set(name,entry);
  };
  const remove=(path:Path,options?:{force?:boolean;recursive?:boolean})=>{
    const name=pathOf(path),entry=entries.get(name);
    if(!entry){if(options?.force)return;throw error('ENOENT',name);}
    if(!(get(dirname(name)).mode&0o200))throw error('EACCES',name);
    if(entry.kind==='directory'){
      const children=[...entries.keys()].filter(path=>below(path,name));
      if(children.length&&!options?.recursive)throw error('ENOTEMPTY',name);
      for(const child of children)entries.delete(child);
    }
    entries.delete(name);
  };
  const open=(path:Path,flags:string|number,mode?:number)=>{
    const name=pathOf(path);
    if(flags==='wx'&&entries.has(name))throw error('EEXIST',name);
    if(flags==='w'||flags==='wx'||flags==='a'&&!entries.has(name))write(name,'',{mode});
    get(name);
    const fd=nextFd++;
    descriptors.set(fd,name);
    cursor.set(fd,0);
    return fd;
  };
  const close=(fd:number)=>{pathOf(fd);descriptors.delete(fd);cursor.delete(fd);locks.delete(fd);};
  const realpath=Object.assign(physical,{native:physical});
  const filesystem={
    existsSync:has,mkdirSync:mkdir,readFileSync:read,writeFileSync:write,lstatSync:stat,statSync:stat,fstatSync:stat,
    chmodSync:(path:Path,mode:number)=>{get(path).mode=mode;},rmSync:remove,unlinkSync:remove,openSync:open,closeSync:close,
    fsyncSync:(fd:number)=>{pathOf(fd);},
    readSync:(fd:number,buffer:Buffer,offset:number,length:number,position:number|null)=>{
      const at=position??cursor.get(fd)!;
      const read=get(fd).bytes.copy(buffer,offset,at,at+length);
      if(position===null)cursor.set(fd,at+read);
      return read;
    },
    appendFileSync:(path:Path,bytes:string|Uint8Array)=>write(path,Buffer.concat([has(path)?get(path).bytes:Buffer.alloc(0),Buffer.from(bytes)])),
    copyFileSync:(from:Path,to:Path)=>write(to,get(from).bytes,{mode:get(from).mode}),
    realpathSync:realpath,
    readlinkSync:(path:Path)=>get(path).target??assert.fail('not a fixture symlink: '+String(path)),
    symlinkSync:(target:string,path:Path)=>{const name=pathOf(path);get(dirname(name));entries.set(name,{...fresh('symlink',0o777),target});},
    utimesSync:(path:Path,_atime:Date,mtime:Date)=>{get(path).mtimeMs=mtime.getTime();},
    mkdtempSync:(prefix:string)=>{const path=prefix+String(++nextTemporary);mkdir(path);return path;},
    readdirSync:(path:Path,options?:{recursive?:boolean;withFileTypes?:boolean;encoding?:string})=>{
      const name=pathOf(path);
      if(get(name).kind!=='directory')throw error('ENOTDIR',name);
      return [...entries].filter(([path])=>options?.recursive?below(path,name):path!==name&&dirname(path)===name)
        .sort(([a],[b])=>a.localeCompare(b,'en')).map(([path,entry])=>options?.withFileTypes?{
          name:basename(path),parentPath:dirname(path),isFile:()=>entry.kind==='file',isDirectory:()=>entry.kind==='directory',
          isSymbolicLink:()=>entry.kind==='symlink',
        }:options?.encoding==='buffer'?Buffer.from(relative(name,path)):relative(name,path));
    },
    renameSync:(from:Path,to:Path)=>{
      const source=pathOf(from),destination=pathOf(to);get(from);get(dirname(destination));
      for(const [path,entry] of [...entries])if(path===source||below(path,source)){
        entries.delete(path);entries.set(destination+path.slice(source.length),entry);
      }
    },
  };
  rejectLiveTestEffects(t,{homeDirectory:join(ROOT,'home'),filesystem,spawnSync:(file:string,argv:string[],options:Parameters<ObservedCommand>[2])=>{
    // Recognize the descriptor helper before commands that also use sh, such as pinned.sh.
    if(file===descriptorLockHelper.command&&descriptorLockHelper.prefix.every((arg,index)=>argv[index]===arg)){
      const fd=options.stdio?.[descriptorLockHelper.handoff];
      assert.ok(typeof fd==='number','flock must use a fixture descriptor');
      const path=pathOf(fd),occupied=[...locks].some(other=>other!==fd&&pathOf(other)===path);
      if(!occupied)locks.add(fd);
      return {status:occupied?descriptorLockHelper.contention:0,signal:null,stdout:'',stderr:''};
    }
    const command=commands.get(file);
    assert.ok(command,'a command left its supplied adapter: '+file);
    return command(file,argv,options);
  }});
  return {root:ROOT,commands,absent,holdShared(path:string){
    mkdir(dirname(path),{recursive:true});
    const fd=open(path,'a');
    locks.add(fd);
    return ()=>close(fd);
  }};
}
