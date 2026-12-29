import assert from 'node:assert/strict';
import {writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {infrastructureProbes,INFRASTRUCTURE_PROBE_BOUND_MS,type ProbeResult,type ProbeRequest} from './infrastructure-probe.ts';
import {ToolingInstrumentError,readStepInstrument} from './step-result.ts';
import {testScratch} from './test-scratch.ts';
import {gateCapabilities} from './environment.ts';
import {commentsOnly} from './comment-changes.ts';
import {toolIdentity} from './artifact-identity.ts';
import {artifactResult} from './artifact-reuse.ts';

const result=(change:Partial<ProbeResult>={}):ProbeResult=>({pid:71,output:['','',''],stdout:'answer',stderr:'',status:0,signal:null,...change});
const timeout=()=>result({error:Object.assign(Error('controlled timeout'),{code:'ETIMEDOUT'})});
const request:ProbeRequest={purpose:'read a declared identity',command:'/owned/tool',args:['--version'],env:{}};
const named=(run:()=>unknown,word:string)=>assert.throws(run,(error:unknown)=>error instanceof ToolingInstrumentError&&error.kind==='tooling-setup'&&error.message.includes(word));

test('one owner preserves input, environment and output bounds without timing a fixture',()=>{
  const input=Buffer.from('source bytes'),env={DECLARED:'value'},stdio:NonNullable<ProbeRequest['stdio']>=['ignore','pipe','pipe',9];let calls=0,simulatedElapsed=0;
  const probe=infrastructureProbes((command,args,options)=>{
    calls++;simulatedElapsed+=120_000;
    assert.equal(command,request.command);assert.deepEqual(args,request.args);
    assert.equal(options.timeout,INFRASTRUCTURE_PROBE_BOUND_MS);assert.equal(options.killSignal,'SIGKILL');assert.equal(options.encoding,'utf8');
    assert.equal(options.input,input);assert.equal(options.env,env);assert.equal(options.cwd,'/owned/tree');assert.equal(options.maxBuffer,12345);
    assert.equal(options.stdio,stdio,'the inherited descriptor belongs to the request owner');
    return result();
  });
  assert.equal(probe({...request,input,env,stdio,cwd:'/owned/tree',maxBuffer:12345}).stdout,'answer');
  assert.equal(calls,1);assert.equal(simulatedElapsed,120_000,'supplied slow completion remains an ordinary answer');
});

for(const [why,answer] of [
  ['wedged-probe',timeout()],['ENOENT',result({error:Object.assign(Error('ENOENT missing executable'),{code:'ENOENT'})})],
  ['SIGKILL',result({signal:'SIGKILL',status:null})],['exit status',result({status:null})],
  ['exited 7',result({status:7,stderr:'tool diagnostic'})],
] as const)test('infrastructure '+why+' is named before any verdict or fallback',()=>{
  const probe=infrastructureProbes(()=>answer);named(()=>probe(request),why);
});

test('ordinary source exits are declared; they never authorize a failed instrument',()=>{
  assert.equal(infrastructureProbes(()=>result({status:2}))({...request,exits:'classify'}).status,2);
  assert.equal(infrastructureProbes(()=>result({status:1}))({...request,exits:[0,1]}).status,1);
  named(()=>infrastructureProbes(timeout)({...request,exits:'classify'}),'read a declared identity');
  named(()=>infrastructureProbes(()=>{throw Error('runner launch failed');})(request),'runner launch failed');
});

test('an owner can set a longer named operation budget without changing the probe default',()=>{
  const bound={milliseconds:900_000,label:'long allocation'};
  const probe=infrastructureProbes((_command,_args,options)=>{
    assert.equal(options.timeout,bound.milliseconds);
    return timeout();
  });
  named(()=>probe({...request,bound}),'900000 ms long allocation bound');
  named(()=>probe({...request,bound:{...bound,milliseconds:0}}),'invalid operation bound');
});

test('a failed probe publishes tooling-setup with its purpose, never a test outcome',t=>{
  const root=testScratch(t,'probe-receipt'),file=join(root,'instrument.json');
  named(()=>infrastructureProbes(timeout)({...request,env:{NTS_GATE_STEP_RESULT:file,NTS_GATE_STEP:'tooling',NTS_GATE_STEP_ATTEMPT:'owned'}}),'wedged-probe');
  const record=readStepInstrument(file,'tooling','owned');assert.equal(record?.kind,'tooling-setup');assert.equal(record?.verdict,'INSTRUMENT');
  assert.match(record?.reason??'',/read a declared identity.*owned\/tool/);
});

test('capability and system-manager questions use supplied answers and propagate named failures',()=>{
  const answer=infrastructureProbes((command,args)=>{
    if(command==='systemctl'){assert.ok(args.includes('ControlGroup'));return result({stdout:'/owned/group\n'});}
    assert.ok(args.includes('--capabilities'));return result({stdout:JSON.stringify({format:[]})});
  });
  assert.deepEqual(gateCapabilities('/owned/tree',['format'],null,answer),[{step:'format',capabilities:[]}]);
  named(()=>gateCapabilities('/owned/tree',['format'],null,infrastructureProbes(timeout)),'gate capability declarations');
});

test('a lexer answer may retain the ordinary gate, while its broken instrument cannot silently fall back',()=>{
  assert.equal(commentsOnly('x.c','// before\n','// after\n',infrastructureProbes(()=>result({status:1}))),false);
  named(()=>commentsOnly('x.c','// before\n','// after\n',infrastructureProbes(timeout)),'C comment tokens');
});

test('tool location and version use the owner and a failed identity is never a cache miss',async t=>{
  const root=testScratch(t,'probe-tool'),tool=join(root,'declared-tool');writeFileSync(tool,'owned bytes '+root);
  const calls:string[]=[];
  const probe=infrastructureProbes(command=>{calls.push(command);return result({stdout:command==='sh'?tool+'\n':'fixture version\n'});});
  named(()=>toolIdentity(tool,{},infrastructureProbes(timeout)),'identify tool');
  const identity=toolIdentity('declared-tool',{},probe) as {version:string};assert.equal(identity.version,'fixture version\n');assert.deepEqual(calls,['sh',tool]);
  const bad=infrastructureProbes(timeout);
  await assert.rejects(artifactResult('jvm-verifies',()=>({files:[],values:toolIdentity('absent-tool',{},bad)}),
    async()=>assert.fail('a broken instrument reached the tool'),(_value):_value is never=>false,'project',{env:{NTS_GATE_REUSE_DIR:root}}),
    (error:unknown)=>error instanceof ToolingInstrumentError&&error.message.includes('locate tool'));
});

test('the wedged-probe guard stops a child that ignores SIGTERM',()=>{
  let stopped=false;
  const probe=infrastructureProbes((_command,_args,options)=>{
    if(options.killSignal==='SIGKILL'){stopped=true;return timeout();}
    return result({stdout:'the child ignored termination and remains live'});
  });
  named(()=>probe(request),'wedged-probe');assert.equal(stopped,true);
});
