import {parentPort,workerData} from 'node:worker_threads';
import {managerPeer,ManagerReplyError,type ManagerReply,type ManagerRequest} from './user-manager-peer.ts';

export type PeerRequest={operation:ManagerRequest;buffer:SharedArrayBuffer};
export type PeerReply={value?:ManagerReply}|{error:string;refused:boolean};

const port=parentPort;
if(!port)throw Error('user manager peer worker lacks its owner port');
const {path,uid,bound}=workerData as {path:string;uid:number;bound:number};

port.on('message',async({operation,buffer}:PeerRequest)=>{
  const flag=new Int32Array(buffer,0,1),payload=new Uint8Array(buffer,4);
  let reply:PeerReply;
  try{reply={value:await managerPeer(path,uid,operation,bound)};}
  catch(error){reply={error:error instanceof Error?error.message:String(error),refused:error instanceof ManagerReplyError};}
  let bytes=Buffer.from(JSON.stringify(reply));
  if(bytes.length>payload.length)bytes=Buffer.from(JSON.stringify({error:'user manager observation exceeded the reply buffer',refused:false}));
  payload.set(bytes);
  Atomics.store(flag,0,bytes.length);Atomics.notify(flag,0);
});
