// Only Peer.Ping and the unit properties used by the gate are exposed. A
// private connection needs neither Hello nor a destination in its headers.
import {createConnection} from 'node:net';

const managerPath='/org/freedesktop/systemd1';
const managerName='org.freedesktop.systemd1';
const busName='org.freedesktop.DBus';
const align=(offset:number,boundary:number)=>Math.ceil(offset/boundary)*boundary;
const limit=1024*1024;
const returnMessage=2,errorMessage=3,signalMessage=4;

export type ManagerRequest={kind:'ping'}|{kind:'slice';unit:string}|{kind:'active';unit:string};
export type SliceState={loadState:string;activeState:string;group:string};
export type ManagerReply=undefined|string|SliceState;
export type ManagerEndpoint={path:string;session:boolean};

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

export function methodCall(serial:number,path:string,iface:string,method:string,args:readonly string[]=[],destination?:string):Buffer{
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
  if(destination)add(6,'s',string(destination));
  if(args.length)add(8,'g',signature('s'.repeat(args.length)));
  const body:Buffer[]=[];
  let bodySize=0;
  for(const arg of args){
    const field=Buffer.concat([Buffer.alloc(align(bodySize,4)-bodySize),string(arg)]);
    bodySize+=field.length;body.push(field);
  }
  return Buffer.concat([Buffer.from([108,1,destination?2:0,1]),u32(bodySize),u32(serial),u32(length),...fields,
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

export function methodReply(bytes:Buffer,serial:number,expected:''|'s'|'v'):string|undefined{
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
  if(fields.get(5)!==serial)throw Error('D-Bus reply names another request');
  const body=new ReadMessage(bytes,align(headerEnd,8));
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
  if(expected==='s')value=body.string();
  if(body.offset!==body.end)throw Error('trailing bytes in D-Bus method reply');
  return value;
}

export async function managerPeer({path,session}:ManagerEndpoint,uid:number,request:ManagerRequest,bound:number):Promise<ManagerReply>{
  const socket=createConnection(path);
  const incoming=socket[Symbol.asyncIterator]();
  const timeout=setTimeout(()=>socket.destroy(Error('user manager did not reply within '+bound+' ms')),bound);
  let pending:Buffer=Buffer.alloc(0),serial=0;
  const take=(size:number)=>{
    const result=pending.subarray(0,size);
    pending=pending.subarray(size);return result;
  };
  const more=async()=>{
    const next=await incoming.next();
    if(next.done)throw Error('user manager closed its connection before replying');
    pending=Buffer.concat([pending,next.value as Buffer]);
    if(pending.length>limit)throw Error('oversize user manager reply');
  };
  const call=async(path:string,iface:string,method:string,args:readonly string[],expected:''|'s'|'v',destination=managerName)=>{
    socket.write(methodCall(++serial,path,iface,method,args,session?destination:undefined));
    for(;;){
      while(pending.length<16)await more();
      const size=messageSize(pending);
      while(pending.length<size)await more();
      const frame=take(size);
      // The manager can announce a unit it loaded while serving this call.
      if(frame[1]!==signalMessage)return methodReply(frame,serial,expected);
    }
  };
  try{
    socket.write('\x00AUTH EXTERNAL '+Buffer.from(String(uid)).toString('hex')+'\r\n');
    let end=pending.indexOf('\r\n');
    while(end<0){
      await more();
      if(pending.length>4096)throw Error('oversize user manager authentication reply');
      end=pending.indexOf('\r\n');
    }
    const auth=take(end+2).toString('ascii');
    if(!/^OK [0-9a-f]{32}\r\n$/.test(auth))throw Error('user manager refused EXTERNAL authentication');
    socket.write('BEGIN\r\n');
    if(session){
      const unique=await call('/org/freedesktop/DBus',busName,'Hello',[],'s',busName);
      if(!unique?.startsWith(':'))throw Error('D-Bus Hello did not assign a unique connection name');
    }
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
