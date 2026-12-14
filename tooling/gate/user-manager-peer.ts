// Only Peer.Ping and the unit properties used by the gate are exposed.
import {createConnection} from 'node:net';
import {lstatSync} from 'node:fs';
import {dirname} from 'node:path';

const managerPath='/org/freedesktop/systemd1';
const managerName='org.freedesktop.systemd1';
const align=(offset:number,boundary:number)=>Math.ceil(offset/boundary)*boundary;
const limit=1024*1024;
const returnMessage=2,errorMessage=3;

export type ManagerRequest={kind:'ping'}|{kind:'slice';unit:string}|{kind:'active';unit:string};
export type SliceState={loadState:string;activeState:string;group:string};
export type ManagerReply=undefined|string|SliceState;

function u32(value:number):Buffer{
  const bytes=Buffer.alloc(4);bytes.writeUInt32LE(value);return bytes;
}

function string(value:string):Buffer{
  const bytes=Buffer.from(value);
  return Buffer.concat([u32(bytes.length),bytes,Buffer.from([0])]);
}

function signature(value:string):Buffer{
  return Buffer.concat([Buffer.from([value.length]),Buffer.from(value,'ascii'),Buffer.from([0])]);
}

export function managerUnitPath(unit:string):string{
  // systemd's bus_label_escape encodes the first digit as well as punctuation.
  const label=Array.from(Buffer.from(unit),(byte,at)=>
    byte>=65&&byte<=90||byte>=97&&byte<=122||at>0&&byte>=48&&byte<=57
      ?String.fromCharCode(byte):'_'+byte.toString(16).padStart(2,'0')).join('');
  return managerPath+'/unit/'+label;
}

export function methodCall(serial:number,path:string,iface:string,method:string,args:readonly string[]=[]):Buffer{
  const fields:Buffer[]=[];
  let length=0;
  const add=(code:number,type:string,value:Buffer)=>{
    const tag=Buffer.concat([Buffer.from([code]),signature(type)]);
    const padding=align(length,8)-length;
    const field=Buffer.concat([Buffer.alloc(padding),tag,value]);
    fields.push(field);length+=field.length;
  };
  add(1,'o',string(path));
  add(2,'s',string(iface));
  add(3,'s',string(method));
  add(6,'s',string(managerName));
  if(args.length)add(8,'g',signature('s'.repeat(args.length)));
  const body:Buffer[]=[];
  let bodySize=0;
  for(const arg of args){
    const field=Buffer.concat([Buffer.alloc(align(bodySize,4)-bodySize),string(arg)]);
    bodySize+=field.length;body.push(field);
  }
  return Buffer.concat([Buffer.from([108,1,0,1]),u32(bodySize),u32(serial),u32(length),...fields,
    Buffer.alloc(align(length,8)-length),...body]);
}

class ReadMessage{
  readonly bytes:Buffer;
  offset:number;
  readonly end:number;
  readonly little:boolean;
  constructor(bytes:Buffer,offset:number,end=bytes.length){
    this.bytes=bytes;this.offset=offset;this.end=end;this.little=bytes[0]===108;
  }
  take(size:number,boundary=1):Buffer{
    const start=align(this.offset,boundary);
    this.offset=start+size;
    if(this.offset>this.end)throw Error('truncated D-Bus field');
    return this.bytes.subarray(start,this.offset);
  }
  number():number{const bytes=this.take(4,4);return this.little?bytes.readUInt32LE():bytes.readUInt32BE();}
  byte():number{return this.take(1)[0]!;}
  text(length:number):string{
    const value=this.take(length+1);
    if(value.indexOf(0)!==length)throw Error('invalid D-Bus string terminator');
    return value.toString('utf8',0,length);
  }
  signature():string{return this.text(this.byte());}
  string():string{return this.text(this.number());}
}

/** Includes both the fixed prefix and the body's aligned start. */
export function messageSize(bytes:Buffer):number{
  if(bytes.length<16)throw Error('truncated D-Bus header');
  if((bytes[0]!==108&&bytes[0]!==66)||bytes[3]!==1)throw Error('invalid D-Bus byte order or version');
  const header=new ReadMessage(bytes,4);
  const body=header.number(),serial=header.number(),fields=header.number();
  const size=align(16+fields,8)+body;
  if(!serial||size>limit)throw Error('invalid D-Bus message size or serial');
  return size;
}

export class ManagerReplyError extends Error{
  readonly nameOnBus:string;
  constructor(nameOnBus:string,message:string){
    super(message?nameOnBus+': '+message:nameOnBus);this.nameOnBus=nameOnBus;
  }
}

function replyFields(bytes:Buffer):{fields:Map<number,string|number>;bodyStart:number}{
  if(bytes.length!==messageSize(bytes)||![returnMessage,errorMessage].includes(bytes[1]!))throw Error('expected a D-Bus method reply');
  const fixed=new ReadMessage(bytes,12),headerEnd=16+fixed.number();
  const header=new ReadMessage(bytes,16,headerEnd);
  const fields=new Map<number,string|number>();
  while(header.offset<headerEnd){
    const code=header.take(1,8)[0]!;
    const type=header.signature();
    const value=type==='u'?header.number():type==='g'?header.signature():type==='s'||type==='o'?header.string():undefined;
    if(value===undefined||fields.has(code))throw Error('invalid D-Bus header field '+code);
    fields.set(code,value);
  }
  return {fields,bodyStart:align(headerEnd,8)};
}

function replyBody(bytes:Buffer,{fields,bodyStart}:ReturnType<typeof replyFields>,expected:''|'v'):string|undefined{
  const body=new ReadMessage(bytes,bodyStart);
  const type=fields.get(8)??'';
  if(bytes[1]===errorMessage){
    const name=fields.get(4);
    if(typeof name!=='string')throw Error('D-Bus error lacks a name');
    throw new ManagerReplyError(name,type==='s'?body.string():'');
  }
  if(type!==expected)throw Error('unexpected D-Bus reply signature '+String(type));
  let value:string|undefined;
  if(expected==='v'){
    if(body.signature()!=='s')throw Error('expected a D-Bus string property');
    value=body.string();
  }
  if(body.offset!==body.end)throw Error('trailing bytes in D-Bus method reply');
  return value;
}

/** Each frame consumes its own length. A signal in the same read as a
 * reply, or one spanning reads, leaves the cursor on the next header. */
export class ManagerMessages{
  #incoming:AsyncIterator<Buffer>;
  #remaining:Buffer;
  #checkDeadline:()=>void;
  constructor(incoming:AsyncIterator<Buffer>,remaining:Buffer,checkDeadline:()=>void){
    this.#incoming=incoming;this.#remaining=remaining;this.#checkDeadline=checkDeadline;
  }
  async #take(size:number,copy=true):Promise<Buffer>{
    if(size<=this.#remaining.length){
      const part=this.#remaining.subarray(0,size);
      this.#remaining=this.#remaining.subarray(size);
      return part;
    }
    const bytes=copy?Buffer.allocUnsafe(size):Buffer.alloc(0);
    let offset=0;
    while(offset<size){
      const available=Math.min(this.#remaining.length,size-offset);
      if(copy)this.#remaining.copy(bytes,offset,0,available);
      offset+=available;
      this.#remaining=this.#remaining.subarray(available);
      if(offset===size)break;
      this.#checkDeadline();
      const next=await this.#incoming.next();
      if(next.done)throw Error('user manager closed its connection before replying');
      this.#remaining=next.value;
    }
    return bytes;
  }
  async reply(serial:number,expected:''|'v'):Promise<string|undefined>{
    for(;;){
      this.#checkDeadline();
      const header=await this.#take(16),size=messageSize(header);
      const isReply=header[1]===returnMessage||header[1]===errorMessage;
      const rest=await this.#take(size-16,isReply);
      if(!isReply)continue;
      const frame=Buffer.concat([header,rest],size);
      const reply=replyFields(frame);
      if(reply.fields.get(5)!==serial)continue;
      if(reply.fields.get(7)!==managerName)throw Error('D-Bus reply did not come from '+managerName);
      this.#checkDeadline();
      return replyBody(frame,reply,expected);
    }
  }
}

export async function managerPeer(path:string,uid:number,request:ManagerRequest,bound:number):Promise<ManagerReply>{
  // This is a peer socket in the uid's protected runtime directory. There
  // is no broker, so the endpoint itself identifies the replying manager.
  const runtime=lstatSync(dirname(dirname(path))),directory=lstatSync(dirname(path)),endpoint=lstatSync(path);
  if([runtime,directory].some(info=>!info.isDirectory()||info.uid!==uid||(info.mode&0o022)!==0)||
      !endpoint.isSocket()||endpoint.uid!==uid)
    throw Error('user manager private socket is outside its protected runtime directory');
  const socket=createConnection(path);
  const incoming=socket[Symbol.asyncIterator]() as AsyncIterator<Buffer>;
  const deadline=new AbortController();
  const timeout=setTimeout(()=>{
    const error=Error('user manager did not reply within '+bound+' ms');
    deadline.abort(error);socket.destroy(error);
  },bound);
  const checkDeadline=()=>deadline.signal.throwIfAborted();
  let pending:Buffer=Buffer.alloc(0),serial=0;
  try{
    // As in sd-bus, send BEGIN with the auth transcript, then wait for OK
    // before writing binary data. A frame received alongside a late BEGIN
    // can otherwise be left in the manager's authentication read buffer.
    socket.write('\x00AUTH EXTERNAL '+Buffer.from(String(uid)).toString('hex')+'\r\nBEGIN\r\n');
    let end=pending.indexOf('\r\n');
    while(end<0){
      checkDeadline();
      const next=await incoming.next();
      if(next.done)throw Error('user manager closed its connection before authenticating');
      pending=Buffer.concat([pending,next.value]);
      end=pending.indexOf('\r\n');
      if(end>4096||(end<0&&pending.length>4096))throw Error('oversize user manager authentication reply');
    }
    const auth=pending.toString('ascii',0,end+2);
    if(!/^OK [0-9a-f]{32}\r\n$/.test(auth))throw Error('user manager refused EXTERNAL authentication');
    const messages=new ManagerMessages(incoming,pending.subarray(end+2),checkDeadline);
    const call=(path:string,iface:string,method:string,args:readonly string[],expected:''|'v')=>{
      socket.write(methodCall(++serial,path,iface,method,args));
      return messages.reply(serial,expected);
    };
    if(request.kind==='ping')return await call(managerPath,'org.freedesktop.DBus.Peer','Ping',[],'');
    const unitPath=managerUnitPath(request.unit);
    const property=async(iface:string,name:string)=>{
      const value=await call(unitPath,'org.freedesktop.DBus.Properties','Get',[iface,name],'v');
      if(value===undefined)throw Error('user manager did not return '+name);
      return value;
    };
    const unit='org.freedesktop.systemd1.Unit';
    if(request.kind==='active')return await property(unit,'ActiveState');
    try{
      const group=await property('org.freedesktop.systemd1.Slice','ControlGroup');
      const loadState=await property(unit,'LoadState');
      // Check terminal state last. The cgroup owner surrounds these reads
      // with its physical path and identity observations.
      const activeState=await property(unit,'ActiveState');
      return {group,loadState,activeState};
    }catch(error){
      if(error instanceof ManagerReplyError&&
        ['org.freedesktop.DBus.Error.UnknownObject','org.freedesktop.systemd1.NoSuchUnit'].includes(error.nameOnBus))
        return {loadState:'not-found',activeState:'inactive',group:''};
      throw error;
    }
  }finally{clearTimeout(timeout);socket.destroy();}
}
