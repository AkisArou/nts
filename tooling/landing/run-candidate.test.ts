import { test } from "node:test";
import assert from "node:assert/strict";
import { ChildProcess, type spawn, type SpawnOptions } from "node:child_process";
import { EventEmitter } from "node:events";
import { PassThrough } from "node:stream";
import { join } from "node:path";
import { parseNodePin } from "../bootstrap/node.ts";
import { fullOwned } from "../census/full-plan.ts";
import { dependencyCapability, sealDependencyCapability, type DependencyCapability } from "../differential/oracle-dependencies.ts";
import { dependencyObservations, digest, canonical, ROOT as ORACLE_SOURCE } from "../differential/oracle-dependency-observations-fixture.ts";
import { ENVIRONMENT_CONTEXT } from "../differential/oracle-seal/main.ts";
import { observed } from "../differential/oracle-test-observations.ts";
import { clippyTarget } from "../gate/build-targets.ts";
import { gateEnvironment } from "../gate/canonical-environment.ts";
import type { GateEnvironment, GateEnvironmentContext } from "../gate/environment-types.ts";
import { acquireHostObservations, hostEnvironment } from "../gate/host-environment.ts";
import { HOST_OBSERVATIONS, hostObservations, type HostObservationFixture, type HostObservations } from "../gate/host-observations.ts";
import type { RunTemporary, RunTemporaryClose } from "../gate/run-temporary.ts";
import { nodeToolchain, toolchainDirectories } from "../gate/toolchain.ts";
import { newWorkerTerminal, workerLifecycle } from "../gate/worker-lifecycle.ts";
import { fixtureDependencyCache } from "../inputs/dependency-inputs.ts";
import { candidateCommand, candidateCommandAsync, candidateEntry, type CandidateCommand } from "./candidate-environment.ts";
import { observedFiles } from "./observed-files-fixture.ts";
import { missingCall, observedRun } from "./run-observations-fixture.ts";

import { assertNoObservedProcessUsers, type TreeProcessObservation } from "./tree-users.ts";

const home="/candidate-home", root=join(home,".cache"), boot="11111111-1111-1111-1111-111111111111";
const descriptor="/observed-host/owned.json", ambient="/observed-host/ambient.json";
const empty=():TreeProcessObservation=>({users:[],ignored:[],unreadable:[]});
type PayloadReply={status?:number|null;signal?:NodeJS.Signals|null;stdout?:string|null;stderr?:string|null;error?:Error};

function observationDescriptor():HostObservationFixture {
  const idle=()=>({some:{avg10:0,totalUsec:0},full:{avg10:0,totalUsec:0}});
  const pressure={identity:"observed",resources:{cpu:idle(),memory:idle(),io:idle()}};
  return {
    version:1,memory:{file:"/observed/memory"},paging:{file:"/observed/paging"},
    disk:{freeBytes:64*2**30,freeInodes:1000},allocated:{kind:"fixed",defaultBytes:0},
    resident:{kind:"fixed",defaultBytes:0},cpu:{kind:"fixed",default:{usageUsec:0,userUsec:0,systemUsec:0}},
    selfCpu:{kind:"fixed",value:{userUsec:0,systemUsec:0}},scopePeak:{kind:"fixed",bytes:0,resettable:true},
    pressure:{kind:"fixed",ownGroup:"/candidate",machine:pressure,default:pressure},
    loopDelay:{kind:"fixed",value:{count:0,maxMs:null,p99Ms:null}},
    clock:{kind:"fixed",now:0},wallClock:{kind:"fixed",now:0},width:{logical:32,available:30},load:[0,0,0],
    processUsers:{kind:"proc",root:"/observed/proc"},unitUsers:{kind:"fixed",units:[]},
  };
}

function candidateFixture() {
  const run=observedRun(join(root,"landing")), files=observedFiles();
  const oracle=dependencyObservations(), tree=run.tree;
  oracle.addSource(tree,oracle.source(ORACLE_SOURCE).work);
  const events:string[]=[], launches:{node:string;request:CandidateCommand;env:NodeJS.ProcessEnv}[]=[];
  const packets=new Map<string,Partial<HostObservationFixture>>([[descriptor,observationDescriptor()],[ambient,observationDescriptor()]]);
  const owners=new Map<string,(roots:readonly string[])=>TreeProcessObservation>([[descriptor,empty],[ambient,empty]]);
  const observe:typeof hostObservations=env=>{
    const name=env?.[HOST_OBSERVATIONS]??missingCall("ambient host view");
    hostObservations(env,path=>JSON.stringify(packets.get(path)??missingCall("host descriptor "+path)));
    return observed<HostObservations>("candidate host",{processUsers:owners.get(name)!,now:()=>0,wallNow:()=>0});
  };
  const temp=(run:string):RunTemporary=>({path:join(run,"tmp"),parent:run,dev:1,ino:3,uid:1000});
  const registry=join(root,"nts-gate/closed-temporaries");
  files.mkdirSync(registry,{recursive:true});
  const recorded=join(registry,"red.json");
  let systemTools=false;
  let allocated=0;
  let helper=oracle.io.helper;
  const gitPaths:string[]=[];
  const plan=(env:NodeJS.ProcessEnv,options:Parameters<typeof gateEnvironment>[1]):GateEnvironment=>{
    events.push("configure");
    return gateEnvironment(env,options,observed<NonNullable<Parameters<typeof gateEnvironment>[2]>>("candidate environment",{
      realpath:path=>path,chooseJdk:()=>undefined,declaredOracleToolchain:(path=tree)=>systemTools?join(path,"node_modules/typescript"):undefined,
      node:()=>"/candidate-node",toolchainDirectories,home:()=>home,hostObservations:observe,assertRunTemporaryOpen:()=>{},
      pruneRunTemporaries:()=>({removed:[],protected:[],retained_bytes:0,free_bytes:null,minimum_free_bytes:null,max_bytes:0}),
      captureRunTemporary(run,previous){
        if(previous)return previous;
        allocated++;
        const owned=temp(run);files.mkdirSync(owned.path,{recursive:true});return owned;
      },
      ownedCacheEnvironment:(_env,{temporary})=>({TMPDIR:temporary,NODE_COMPILE_CACHE:join(temporary,"node-cache")}),
      assertSealedOracleRun:inherited=>oracle.assertSealed(JSON.parse(inherited.NTS_ORACLE_DEPENDENCIES!),inherited),
      exists:path=>systemTools&&String(path).endsWith("/pnpm-lock.yaml"),
      dependencyCapability:(source,directory,admission,step,env,temporary)=>dependencyCapability(source,directory,admission,step,env,temporary,{
        ...oracle.io.repository,head(source,env){gitPaths.push(env?.PATH??"");return oracle.io.repository.head(source,env);},
      },helper),
      linux:()=>true,
      resolutionOwner:path=>({pid:73,birth:"fake-birth",root:{path,dev:1,ino:2,uid:1000}}),
      nodeResolutionDirectory:owner=>owner?.root.path??missingCall("oracle resolution owner"),
    }));
  };
  const base:NodeJS.ProcessEnv={HOME:home,CARGO_HOME:join(home,".cargo"),PATH:"/launcher/tools:/usr/bin",[HOST_OBSERVATIONS]:ambient};
  const request=(command:readonly string[],overrides:Partial<CandidateCommand>={}):CandidateCommand=>({tree,run:run.run,owned:{[HOST_OBSERVATIONS]:descriptor},command,...overrides});
  const finish=(owned:RunTemporary,_home:string,green:boolean,{host}:Parameters<NonNullable<Parameters<typeof candidateEntry>[3]>["finishTemporary"]>[3]={}):RunTemporaryClose=>{
    const image=join(owned.path,"compat-image/tree");
    const reading=host!.processUsers([owned.path]);
    let reason:string|undefined;
    try{assertNoObservedProcessUsers(reading);}catch(error){reason=(error as Error).message;}
    const oracle_images:NonNullable<RunTemporaryClose["oracle_images"]>=[];
    if(files.existsSync(image))oracle_images.push(reason
      ? {path:image,bytes:null,state:`kept: ${reason}`} : {path:image,bytes:14,state:"dropped"});
    if(reason){
      assert.equal(green,false,reason);
      files.record(recorded,{owned,oracle_images});
    }else{
      if(files.existsSync(image))files.rmSync(image,{recursive:true});
      if(green)files.rmSync(owned.path,{recursive:true,force:true});
      files.rmSync(recorded,{force:true});
    }
    return {path:owned.path,state:green?"removed after green":"retained after red",oracle_images};
  };
  type PayloadEffects=NonNullable<Parameters<typeof candidateEntry>[3]>;
  let factory:Awaited<ReturnType<PayloadEffects["load"]>>["gateEnvironment"]=plan;
  let payload:(command:readonly string[],env:NodeJS.ProcessEnv)=>PayloadReply|Promise<PayloadReply> = command=>missingCall("payload "+command.join(" "));
  const entry=async (wire:string,launcher:NodeJS.ProcessEnv)=>{
    let stdout="",stderr="",receipt:string|null=null;
    const status=await candidateEntry(()=>wire,launcher,line=>{stderr+=line+"\n";},{
      load:async module=>{assert.equal(module,join(tree,"tooling/gate/canonical-environment.ts"));return {gateEnvironment:factory};},
      acquire:(base,owned)=>{events.push("acquire");return acquireHostObservations(base,owned,observe);},
      ownTemporary:(temporary,env,host)=>({close:green=>finish(temporary,env.HOME!,green,{host})}),
      finishTemporary:finish,
      start(command,args,options) {
        const child=new ChildProcess();
        events.push("payload");
        void Promise.resolve().then(()=>payload([command,...args],options?.env??{})).then(reply=>{
          stdout=reply.stdout??"";stderr+=reply.stderr??"";
          if(reply.error)child.emit("error",reply.error);
          child.emit("close",reply.status??null,reply.signal??null);
        },error=>{child.emit("error",error);child.emit("close",null,null);});
        return child;
      },
      receipt:value=>{receipt=JSON.stringify(value);},
    });
    return {status,stdout,stderr,receipt};
  };
  let nonce=0;
  const transport:NonNullable<Parameters<typeof candidateCommandAsync>[4]>={
    start:((program:string,args:string[],options:SpawnOptions)=>{
      assert.ok(options.detached,"the candidate is owned independently");
      assert.equal(args.length,1,"the candidate launcher owns its entry point");
      const child=new ChildProcess(), streams=[new PassThrough(),new PassThrough(),new PassThrough(),new PassThrough()] as const;
      Object.assign(child,{stdin:streams[0],stdout:streams[1],stderr:streams[2],stdio:streams});
      let wire="";
      streams[0].on("data",part=>{wire+=String(part);});
      streams[0].once("finish",()=>{
        const request=JSON.parse(wire) as CandidateCommand;
        launches.push({node:program,request,env:options.env??{}});
        void entry(wire,options.env??{}).then(reply=>{
          if(reply.stdout)streams[1].write(reply.stdout);
          if(reply.stderr)streams[2].write(reply.stderr);
          if(reply.receipt)streams[3].write(reply.receipt);
          child.emit("close",reply.status,null);
        },error=>{child.emit("error",error);child.emit("close",null,null);});
      });
      return child;
    }) as typeof spawn,
    group:()=>({pid:42,started:1,observation:{version:1,pid:42,started:1,boot},assertEmpty:()=>{events.push("group empty");},signal:()=>missingCall("candidate group signal")}),
    mkdir:path=>files.mkdirSync(path,{recursive:true}),
    receipt:(path,value)=>{events.push("group receipt");files.record(path,value);},
    remove:path=>{events.push("remove group receipt");files.rmSync(path);},
    uuid:()=>"11111111-1111-1111-1111-"+String(++nonce).padStart(12,"0"),
  };
  const child=(req:CandidateCommand,env=base)=>candidateCommandAsync("/candidate-node",req,env,{},transport);
  const setToolchain=(version:string|undefined)=>{
    run.effects.toolchain=(_tree,launcher,installations)=>nodeToolchain(parseNodePin("nodejs 99.1.0\n"),launcher,installations!,
      ()=>version?{status:0,stdout:"v"+version+"\n"}:{status:null,stdout:"",error:Object.assign(Error("installation missing"),{code:"ENOENT"})});
  };
  const throughRun=()=>{
    run.effects.candidate=(node,req,env)=>candidateCommandAsync(node,{...req,owned:{[HOST_OBSERVATIONS]:descriptor,NTS_TOOLING_SLICE:"observed.slice",...req.owned}},env,{},transport);
    const owners=run.candidate;
    payload=(command,env)=>{
      const owned=Object.fromEntries(Object.entries(env).filter((row):row is [string,string]=>row[1]!==undefined));
      const prepared={command,owned,tree,run:env.NTS_GATE_RUN_DIR!};
      return command[0]==="sh"?owners.runner(prepared,undefined,{environment:JSON.parse(env[ENVIRONMENT_CONTEXT]!).report}):owners.build(prepared);
    };
  };
  return {
    run,tree,files,oracle,plan,temp,base,request,events,launches,packets,owners,recorded,registry,finish,entry,transport,child,throughRun,setToolchain,gitPaths,
    get allocated(){return allocated;},
    configure:(next:typeof factory)=>{factory=next;},
    payload:(next:typeof payload)=>{payload=next;},
    useOracle:(producer?:()=>string)=>{systemTools=true;if(producer)helper=producer;},
  };
}

test("a downlevel candidate closes a red image with its owned view instead of the ambient empty view",async t=>{
  for(const held of [true,false])await t.test(held?"owned holder keeps the image":"owned empty view permits disposal",async()=>{
    const f=candidateFixture(),request=f.request(["red-image"],{discardTemporary:true}),owned=f.temp(request.run);
    const image=join(owned.path,"compat-image/tree");
    if(held)f.owners.set(descriptor,()=>({users:[{pid:42,command:"worker",where:"an open file",link:"fd/3",path:image}],ignored:[],unreadable:[]}));
    f.configure((env,options)=>{const {observations:_view,...legacy}=f.plan(env,options);return legacy;});
    let closed:RunTemporaryClose|undefined;
    f.payload((_command,env)=>{
      f.files.mkdirSync(image,{recursive:true});f.files.writeFileSync(join(image,"payload"),"identity bytes");
      const view=observed<HostObservations>("red image host",{processUsers:f.owners.get(env[HOST_OBSERVATIONS]!)!});
      closed=f.finish(owned,home,false,{host:view});
      return {status:1};
    });
    const result=await f.child(request);
    assert.equal(result.status,held?2:1,result.stderr??"");assert.equal(result.signal,null);
    if(held)assert.match(result.error!.message,/process 42 owns fd/);else assert.equal(result.error,undefined);
    assert.equal(closed?.state,"retained after red");
    const rows=f.files.readdirSync(f.registry);
    if(held){
      assert.deepEqual(closed!.oracle_images,[{path:image,bytes:null,state:"kept: process 42 owns fd/3 in "+image}]);
      assert.equal(f.files.readFileSync(join(image,"payload"),"utf8"),"identity bytes");
      assert.equal(rows.length,1);const registered=JSON.parse(f.files.readFileSync(f.recorded,"utf8"));
      assert.deepEqual(registered.oracle_images,closed!.oracle_images);assert.equal(registered.owned.path,owned.path);
      assert.equal(f.finish(owned,home,true,{host:observed<HostObservations>("departed owner",{processUsers:empty})}).state,"removed after green");
    }else{
      assert.equal(closed!.oracle_images!.length,1);assert.equal(closed!.oracle_images![0]!.state,"dropped");assert.ok(closed!.oracle_images![0]!.bytes!>0);
      assert.equal(f.files.existsSync(image),false);assert.equal(f.files.existsSync(owned.path),false);assert.deepEqual(rows,[]);
    }
  });
});

test("the candidate launcher validates its owned view before a downlevel factory can allocate",async()=>{
  const f=candidateFixture(),req=f.request(["/must-not-start"]);
  f.configure((env,options)=>{const {observations:_view,...legacy}=f.plan(env,options);return legacy;});
  delete f.packets.get(descriptor)!.processUsers;
  const result=await f.child(req);
  assert.equal(result.status,2);assert.match(result.error!.message,/host observation processUsers is missing or invalid/);
  assert.equal(f.events.includes("configure"),false);assert.equal(f.allocated,0);
  assert.equal(f.files.existsSync(join(req.run,"tmp/compat-image/tree")),false);
  assert.deepEqual(f.files.readdirSync(req.run),["candidate-groups"]);
  assert.deepEqual(f.files.readdirSync(join(req.run,"candidate-groups")),[]);
});

test("a candidate that rewrites its owned observation descriptor refuses before the payload",async()=>{
  const f=candidateFixture(),req=f.request(["/must-not-start"],{discardTemporary:true});
  f.configure((env,options)=>{
    const plan=f.plan(env,options);
    plan.env[HOST_OBSERVATIONS]=ambient;
    return plan;
  });
  const result=await f.child(req);
  assert.equal(result.status,2);assert.match(result.error!.message,/candidate environment changed the owned host observation descriptor: NTS_HOST_OBSERVATIONS/);
  assert.equal(f.events.includes("payload"),false);
  assert.equal(f.files.existsSync(join(req.run,"tmp")),false,"the launcher closes its empty temporary with the held view");
});

test("a runner's in-process provisioning ignores a launcher-supplied Git",async()=>{
  const f=candidateFixture();f.useOracle();
  const wanted=["rustfmt"];
  f.payload((_command,env)=>{
    const plan=f.plan({...env,PATH:"/launcher/tools:/usr/bin"},{run:f.run.run,oracleRoot:f.tree});
    const cap=JSON.parse(plan.env.NTS_ORACLE_DEPENDENCIES!) as DependencyCapability;
    assert.equal(cap.sourceRevision,f.oracle.source(f.tree).head);
    assert.equal(plan.report.canonical,true);
    assert.deepEqual(wanted,["rustfmt"]);
    return {status:0};
  });
  const result=await f.child(f.request(["plan-gate"],{owned:{[HOST_OBSERVATIONS]:descriptor,NTS_GATE_STEPS:wanted.join(" ")}}));
  assert.equal(result.status,0,(result.stdout??"")+(result.stderr??""));
  assert.ok(f.gitPaths.length);
  assert.ok(f.gitPaths.every(path=>!path.includes("/launcher/tools")));
});

test("a landing launches the candidate's pinned Node and forwards it to the build and child commands",async()=>{
  const f=candidateFixture(),pin="99.1.0",installations="/observed-installations";
  f.setToolchain(pin);f.throughRun();
  const runner=f.run.candidate.runner;
  f.run.candidate.runner=request=>{
    assert.equal(request.owned.PATH!.split(":")[0],join(installations,pin,"bin"));
    return runner(request);
  };
  const original=f.run.candidate.build;
  f.run.candidate.build=request=>{
    assert.equal(request.owned.PATH!.split(":")[0],join(installations,pin,"bin"));
    return original(request);
  };
  const ran=await f.run.execute(["build","rustfmt"],{env:f.base,nodeInstallations:installations});
  assert.equal(ran.state,"green",ran.message);
  assert.ok(f.launches.some(call=>call.request.command.includes(join(f.tree,"tooling/gate/all.sh"))));
  assert.ok(f.launches.every(call=>call.node===join(installations,pin,"bin/node")));
});

test("missing and wrong-version candidate Node installations hold without a launcher fallback",async t=>{
  for(const present of [false,true])await t.test(present?"wrong version":"not installed",async()=>{
    const f=candidateFixture();f.setToolchain(present?"98.0.0":undefined);f.throughRun();
    const rustRecords=[{revision:"a".repeat(40),decision:{record:"absent-live" as const,reason:"unverified-record: no accepted blob",blob:null}}];
    const ran=await f.run.execute(["rustfmt"],{env:f.base,nodeInstallations:"/observed-installations",rustRecords});
    assert.equal(ran.state,"held");assert.match(ran.message,/pinned Node 99\.1\.0/);
    assert.match(ran.message,/asdf install nodejs 99\.1\.0/);assert.deepEqual(f.launches,[]);
    assert.deepEqual(JSON.parse(f.run.files.readFileSync(join(f.run.run,"landing.json"),"utf8")).rustRecords,rustRecords);
  });
});

test("the candidate creates its build and gate environment with its own changed producer",async()=>{
  const f=candidateFixture(),expected=digest("candidate provisioner"),wrong=f.oracle.cap("wrong-producer",f.tree);
  f.useOracle(()=>expected);
  const io={...f.oracle.io,helper:()=>expected};
  await assert.rejects(sealDependencyCapability(wrong,canonical(wrong),undefined,io),/oracle dependency provisioner source mismatch/);
  f.throughRun();
  const build=f.run.candidate.build,runner=f.run.candidate.runner;
  const payloadEnvironments:NodeJS.ProcessEnv[]=[];
  f.run.candidate.build=request=>{payloadEnvironments.push(request.owned);return build(request);};
  f.run.candidate.runner=request=>{payloadEnvironments.push(request.owned);return runner(request);};
  const ran=await f.run.execute(["build","rustfmt"],{env:f.base});
  assert.equal(ran.state,"green",ran.message);
  assert.equal(payloadEnvironments.length,2);
  for(const env of payloadEnvironments){
    assert.equal(JSON.parse(env.NTS_ORACLE_DEPENDENCIES!).helperSha256,expected);
    assert.equal(JSON.parse(env[ENVIRONMENT_CONTEXT]!).report.canonical,true);
  }
  const full=join(root,"full"), owned=fullOwned({candidate:false,commit:f.run.commit,label:"MAIN",run:full,tree:f.tree,target:f.run.target},["rustfmt"]);
  const cache=fixtureDependencyCache(f.tree,path=>path);
  const measured=f.plan(hostEnvironment(f.base),{run:full,oracleRoot:f.tree,owned:{...owned,...cache.owned,[HOST_OBSERVATIONS]:descriptor}});
  assert.equal(JSON.parse(measured.env.NTS_ORACLE_DEPENDENCIES!).helperSha256,expected);
  assert.equal(measured.report.canonical,true);
});

test("a candidate missing the gateEnvironment contract is refused by name without executing its build",async()=>{
  const f=candidateFixture();f.configure(undefined);f.throughRun();
  const ran=await f.run.execute(["build"],{env:f.base});
  assert.equal(ran.state,"red");assert.equal(f.events.includes("payload"),false);
  assert.match(f.run.files.readFileSync(ran.steps[0]!.log!,"utf8"),/candidate environment contract: .*canonical-environment.ts must export gateEnvironment/);
});

test("an exception creating the candidate environment holds the landing instead of failing its build",async()=>{
  const f=candidateFixture();f.configure(()=>{throw Error("candidate environment setup control");});f.throughRun();
  const ran=await f.run.execute(["build"],{env:f.base,attempts:1});
  assert.equal(ran.state,"held");assert.equal(ran.steps[0]!.verdict,"INSTRUMENT");
  assert.match(ran.steps[0]!.reason!,/candidate environment setup control/);
  assert.equal(f.events.includes("payload"),false);
});

test("the candidate environment launcher preserves killed and unstarted build observations",async()=>{
  for(const killed of [true,false]){
    const f=candidateFixture();
    f.payload(()=>killed?{signal:"SIGTERM"}:{error:Object.assign(Error("spawn observed ENOENT"),{code:"ENOENT"})});
    const result=await f.child(f.request(["build"]));
    if(killed)assert.equal(result.signal,"SIGTERM");
    else{
      assert.match(result.error!.message,/ENOENT/);
      assert.equal((result.error as NodeJS.ErrnoException).code,"ENOENT");
    }
  }
});

test("a candidate gate rebinds an equal-input foreign oracle image but holds its own changed seal",async t=>{
  for(const foreign of [true,false])await t.test(foreign?"foreign root reuses the image under its own seal":"same-root corruption holds",async()=>{
    const f=candidateFixture();f.useOracle();
    const source=foreign?ORACLE_SOURCE:f.tree;
    const cache=fixtureDependencyCache(f.tree,path=>path),parentCache=fixtureDependencyCache(source,path=>path);
    const req=f.request(["measure"],{owned:cache.owned});
    const planned=f.plan(f.base,{run:req.run,oracleRoot:source,oracleAdmissionContext:"gate",owned:{[HOST_OBSERVATIONS]:descriptor,...parentCache.owned}});
    const before=await sealDependencyCapability(JSON.parse(planned.env.NTS_ORACLE_DEPENDENCIES!),planned.env,undefined,f.oracle.io);
    const raw=JSON.stringify(before),parentContext=JSON.parse(planned.env[ENVIRONMENT_CONTEXT]!) as GateEnvironmentContext;
    parentContext.owned.NTS_ORACLE_DEPENDENCIES=raw;
    parentContext.report.host.NTS_ORACLE_DEPENDENCIES=raw;
    const parent={...planned.env,NTS_ORACLE_DEPENDENCIES:raw,[ENVIRONMENT_CONTEXT]:JSON.stringify(parentContext)};
    const original=f.oracle.required(before.seal!.record);
    assert.equal(before.source,source);
    if(!foreign)f.oracle.write(before.seal!.record,Buffer.concat([original,Buffer.from(" ")]));
    let observed:DependencyCapability|undefined,context:GateEnvironmentContext|undefined;
    f.payload(async(_command,env)=>{
      context=JSON.parse(env[ENVIRONMENT_CONTEXT]!);
      for(const [name,value] of Object.entries(cache.owned)){
        assert.equal(context!.owned[name],value,name);
        assert.equal(env[name],value,name);
      }
      observed=await sealDependencyCapability(JSON.parse(env.NTS_ORACLE_DEPENDENCIES!),env,undefined,f.oracle.io);
      return {status:0};
    });
    const result=await f.child(req,parent);
    if(foreign){
      assert.equal(result.status,0,result.stderr??"");
      const after=observed!;
      assert.equal(after.source,f.tree);assert.equal(after.directory,before.directory);assert.equal(after.seal!.record,before.seal!.record);
      assert.equal(after.seal!.version,2);assert.equal(after.seal!.source,f.tree);assert.equal(after.seal!.sourceRevision,after.sourceRevision);
      assert.deepEqual(after.admission,before.admission);
      assert.equal(digest(f.oracle.required(before.seal!.record)),digest(original));
      assert.equal(f.oracle.json(before.seal!.record).source,before.source);
      assert.deepEqual(context!.temporary,planned.temporary);
    }else{
      assert.notEqual(result.status,0);assert.match((result.stderr??"")+(result.error?.message??""),/oracle dependency.*(?:changed|identity|seal)/);
      assert.equal(f.events.includes("payload"),false);
      assert.deepEqual(f.oracle.required(before.seal!.record),Buffer.concat([original,Buffer.from(" ")]));
    }
  });
});

test("the candidate launcher refuses a malformed inherited oracle grant before executing a command",async()=>{
  const f=candidateFixture();f.useOracle();
  const planned=f.plan(f.base,{run:f.run.run,oracleRoot:f.tree,owned:{[HOST_OBSERVATIONS]:descriptor}});
  const context=JSON.parse(planned.env[ENVIRONMENT_CONTEXT]!),cap=JSON.parse(planned.env.NTS_ORACLE_DEPENDENCIES!);
  cap.version=0;
  const raw=JSON.stringify(cap);context.owned.NTS_ORACLE_DEPENDENCIES=raw;context.report.host.NTS_ORACLE_DEPENDENCIES=raw;
  const result=await f.child(f.request(["/must-not-start"],{owned:{}}),{...planned.env,NTS_ORACLE_DEPENDENCIES:raw,[ENVIRONMENT_CONTEXT]:JSON.stringify(context)});
  assert.equal(result.status,2);assert.match(result.stderr!,/invalid owned oracle dependency handoff/);
  assert.match(result.error!.message,/invalid owned oracle dependency handoff/);assert.equal(f.events.includes("payload"),false);
});

test("the real gate runner selects the declared Clippy cache",async()=>{
  const f=candidateFixture();f.throughRun();
  const runner=f.run.candidate.runner;
  let target:string|undefined;
  f.run.candidate.runner=request=>{
    assert.equal(request.owned.NTS_GATE_STEPS,"clippy");
    target=clippyTarget(request.owned.CARGO_TARGET_DIR!);
    return runner(request);
  };
  const ran=await f.run.execute(["build","clippy"],{env:f.base});
  assert.equal(ran.state,"green",ran.message);
  assert.equal(target,join(f.run.target,"clippy"));
  assert.equal(f.run.files.existsSync(join(f.run.target,"debug")),false);
});

test("synchronous transaction and asynchronous candidate launchers share output and child receipts",async()=>{
  const f=candidateFixture(),request=f.request(["emit"]);
  f.payload(()=>({status:7,stdout:"out",stderr:"err"}));
  const sync=candidateCommand("/candidate-node",request,f.base,{},(program,args,options)=>{
    assert.equal(program,"/candidate-node");assert.equal(args.length,1);assert.equal(options.cwd,f.tree);
    assert.deepEqual(JSON.parse(String(options.input)),{...request,node:program,treeLock:false});
    return {pid:42,status:7,signal:null,stdout:"out",stderr:"err",output:[null,"out","err",JSON.stringify({signal:null,error:null})]};
  });
  const asyncResult=await f.child(request);
  const fields=(result:typeof asyncResult)=>({status:result.status,signal:result.signal,stdout:result.stdout,stderr:result.stderr,error:result.error?.message});
  assert.deepEqual(fields(asyncResult),fields(sync));assert.equal(asyncResult.status,7);assert.equal(asyncResult.stdout,"out");assert.equal(asyncResult.stderr,"err");
  assert.deepEqual(f.events.filter(event=>event.includes("group")),["group receipt","group empty","remove group receipt"]);
});

test("a candidate child leaves the parent available to join a real Worker",async()=>{
  const f=candidateFixture(),ready=Promise.withResolvers<void>(),release=Promise.withResolvers<void>(),reports:string[]=[];
  const terminal=newWorkerTerminal();
  const worker=Object.assign(new EventEmitter(),{
    postMessage(){queueMicrotask(()=>{worker.emit("message",{kind:"stopped",peak:0});worker.emit("exit",0);});},
    unref(){},async terminate(){return missingCall("terminate observed worker");},
  });
  Atomics.store(terminal,0,71n);
  const life=workerLifecycle(worker,"candidate worker control",line=>reports.push(line),{wallNow:()=>101,arm:()=>()=>{}},terminal);
  f.payload(async()=>{ready.resolve();await release.promise;return {status:0};});
  let returned=false;
  const pending=f.child(f.request(["wait-for-release"]));void pending.then(()=>{returned=true;});
  try{
    await ready.promise;
    life.stop();await life.closed;
    assert.equal(returned,false,"child finished before parent Worker delivery control");
    assert.equal(Atomics.load(terminal,0),71n);
    assert.ok(reports.some(line=>line.includes('"workerTerminalHookAt":71')&&line.includes('"exitObservedAt":101')));
  }finally{release.resolve();}
  const result=await pending;
  assert.equal(result.status,0,(result.stdout??"")+(result.stderr??""));
});
