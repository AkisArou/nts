import { startTestUnit, testUserManager } from "./test-unit.ts";
import test from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import {existsSync,mkdirSync,readFileSync,writeFileSync,symlinkSync} from 'node:fs';
import {createHash,randomUUID} from 'node:crypto';
import {join,relative} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {testScratch} from './test-scratch.ts';
import {fixtureEnvironment,testEnvironment} from './test-environment.ts';
import {CommandLifetime,COMMAND_CLOSE_MS} from '../differential/command-entry/main.ts';
import {spawnTest,waitFor} from './test-wait.ts';
import {copyModuleClosure} from './module-closure-fixture.ts';
import {moduleClosure} from './module-closure.ts';
import {readStepInstrument} from './step-result.ts';
import {ORACLE_EXECUTION_FILES,oracleRecipeIdentity} from '../differential/oracle-runtime.ts';

const helper=new URL('../differential/command-entry/main.ts',import.meta.url).href;
function run(file:string){return spawnSync(process.execPath,[file],{env:testEnvironment(),encoding:'utf8'});}

test('sealed execution owns the exact command-entry module closure',()=>{
 const prefix='tooling/differential/';
 const actual=moduleClosure(['tooling/differential/command-entry/main.ts']).map(file=>{
  assert.ok(file.startsWith(prefix+'command-entry/'),'command entry must remain a Node-only leaf: '+file);
  return file.slice(prefix.length);
 }).sort();
 const declared=ORACLE_EXECUTION_FILES.filter(file=>file.startsWith('command-entry/')).slice().sort();
 assert.deepEqual(declared,actual,'every command-entry import must be a sealed execution asset');
});

test('the native oracle seal grows from a new TypeScript reader alone',t=>{
 const root=testScratch(t,'native-oracle-inputs'),assets=join(root,'tooling/differential'),out=join(root,'out');
 const executable=join(root,process.platform==='win32'?'generate.exe':'generate');
 const generator=fileURLToPath(new URL('../differential/build.rs',import.meta.url));
 const env=fixtureEnvironment(t),cwd=fileURLToPath(new URL('../..',import.meta.url));
 const built=spawnTest('rustc',['--edition=2024',generator,'-o',executable],{cwd,env,encoding:'utf8'},'compile the oracle inventory generator');
 assert.equal(built.status,0,built.stderr);
 copyModuleClosure(['tooling/differential/oracle-runtime.ts'],root);
 // Keep a fixture-owned supervisor source while the TypeScript inputs vary.
 mkdirSync(join(assets,'src'));
 writeFileSync(join(assets,'src/lib.rs'),'pub fn supervise() {}\n');
 mkdirSync(out);
 const generate=()=>spawnTest(executable,[],{env:{...env,CARGO_MANIFEST_DIR:assets,OUT_DIR:out},encoding:'utf8'},'generate the native oracle inventory');
 const table=()=>{
  const result=generate();assert.equal(result.status,0,result.stderr);
  const generated=readFileSync(join(out,'oracle_inputs.rs'),'utf8');
  const execution=/^pub\(super\) const EXECUTION_FILES:[^=]+?= &\[\n([\s\S]*?)^\];/m.exec(generated)?.[1];
  assert.ok(execution,'the generated native execution table exists');
  return execution.trimEnd().split('\n').map(row=>{
   const entry=/^    \("([^"]+)", include_bytes!\(concat!\(env!\("CARGO_MANIFEST_DIR"\), "\/([^"]+)"\)\)\),$/.exec(row);
   assert.ok(entry,row);
   const [,name,input]=entry;
   assert.equal(name,input,'each execution row embeds its named input');
   return input!;
  });
 };
 const hash=(bytes:Buffer|string)=>createHash('sha256').update(bytes).digest('hex');
 const identity=(paths:readonly string[])=>hash(JSON.stringify(paths.map(path=>hash(readFileSync(join(assets,path))))));
 const before=table();
 assert.deepEqual(before,ORACLE_EXECUTION_FILES);
 assert.equal(identity(before),oracleRecipeIdentity().executionSha256);

 const runtime=join(assets,'oracle-runtime.ts'),source=readFileSync(runtime,'utf8');
 const name='private-execution-input.ts',opening='const EXECUTION_INPUTS=[\n';
 const withReader=(file:string)=>source.replace(opening,opening+`  new URL('./${file}',import.meta.url),\n`);
 writeFileSync(join(assets,name),'export {};\n');
 writeFileSync(runtime,withReader(name));
 const after=table();
 assert.deepEqual(after,[name,...before]);
 assert.notEqual(identity(after),identity(before));

 const output=join(out,'oracle_inputs.rs'),complete=readFileSync(output);
 const malformed=withReader(name).replace(`new URL('./${name}',import.meta.url)`,`new URL('./${name}',base)`);
 for(const [invalid,expected] of [
  [malformed,/oracle-runtime\.ts:\d+: invalid EXECUTION_INPUTS entry/],
  [withReader(before[0]!),/oracle-runtime\.ts:\d+: duplicate oracle input/],
  [source.replace(opening,'const EXECUTION_INPUTS = [\n'),/oracle-runtime\.ts:\d+: invalid EXECUTION_INPUTS opening/],
 ] as const){
  writeFileSync(runtime,invalid);
  const result=generate();assert.notEqual(result.status,0);assert.match(result.stderr,expected);
  assert.deepEqual(readFileSync(output),complete,'a refused declaration cannot publish a partial inventory');
 }
});

test('the shared entry accepts sync and async statuses and preserves a command-owned status',t=>{
 const root=testScratch(t,'command-entry-status');
 for(const [name,body] of [['sync','return 7;'],['async','await Promise.resolve(); return 7;'],['owned','process.exitCode=7;']] as const){
  const file=join(root,name+'.mjs');
  writeFileSync(file,`import {runAsCommand} from ${JSON.stringify(helper)};runAsCommand(import.meta.url,${name==='async'?'async ':''}()=>{process.stdout.write('ran');${body}});`);
  const result=run(file);assert.equal(result.status,7,result.stderr);assert.equal(result.stdout,'ran');assert.equal(result.stderr,'');
 }
});

test('the shared entry reports synchronous throws and rejected commands once with exit one',t=>{
 const root=testScratch(t,'command-entry-error');
 for(const async of [false,true]){
  const file=join(root,'error-'+async+'.mjs');
  writeFileSync(file,`import {runAsCommand} from ${JSON.stringify(helper)};runAsCommand(import.meta.url,${async?'async ':''}()=>{throw Error('command failed');});`);
  const result=run(file);assert.equal(result.status,1);assert.equal(result.stdout,'');assert.equal(result.stderr.match(/Error: command failed/g)?.length,1);
 }
});

test('handled instrumentation retains its kind receipt for sync and rejected commands',t=>{
 const root=testScratch(t,'command-entry-instrument');
 for(const async of [false,true]){
  const file=join(root,'instrument-'+async+'.mjs'),packet=join(root,'packet-'+async+'.json'),drained=join(root,'drained-'+async);
  const instrument=new URL('../differential/command-entry/instrument.ts',import.meta.url).href;
  writeFileSync(file,`import {writeFileSync} from 'node:fs';import {runAsCommand,registerCommandCloser} from ${JSON.stringify(helper)};import {ToolingInstrumentError} from ${JSON.stringify(instrument)};runAsCommand(import.meta.url,${async?'async ':''}()=>{registerCommandCloser('private drain',{close:()=>writeFileSync(${JSON.stringify(drained)},'drained')});throw new ToolingInstrumentError('tooling-setup','private instrument refused');});`);
  const result=spawnSync(process.execPath,[file],{env:testEnvironment({NTS_GATE_STEP:'entry-control',NTS_GATE_STEP_ATTEMPT:'private',NTS_GATE_STEP_RESULT:packet}),encoding:'utf8'});
  assert.equal(result.status,1,result.stderr);
  assert.equal(readFileSync(drained,'utf8'),'drained');
  assert.deepEqual(readStepInstrument(packet,'entry-control','private'),{version:1,verdict:'INSTRUMENT',kind:'tooling-setup',step:'entry-control',attempt:'private',reason:'private instrument refused'});
 }
});

test('an unsettled command fails at event-loop drain with the top-level-await exit code',t=>{
 const root=testScratch(t,'command-entry-unsettled'),file=join(root,'unsettled.mjs'),control=join(root,'top-level.mjs');
 writeFileSync(control,'await new Promise(()=>{});');
 writeFileSync(file,`import {runAsCommand} from ${JSON.stringify(helper)};runAsCommand(import.meta.url,()=>new Promise(()=>{}));`);
 const original=run(control),result=run(file);
 assert.equal(original.status,13,original.stderr);assert.equal(result.status,original.status,result.stderr);
 assert.equal(result.stdout,'');assert.match(result.stderr,/INSTRUMENT: command entry .*unsettled\.mjs: main did not settle before the event loop drained/);
});

test('a command settled by a beforeExit listener completes like top-level await',t=>{
 const root=testScratch(t,'command-entry-drain-completion'),file=join(root,'completion.mjs'),control=join(root,'top-level.mjs');
 const body="await new Promise(resolve=>process.once('beforeExit',resolve));";
 writeFileSync(control,body);
 writeFileSync(file,`import {runAsCommand} from ${JSON.stringify(helper)};runAsCommand(import.meta.url,async()=>{${body}});`);
 for(const path of [control,file]){const result=run(path);assert.equal(result.status,0,result.stderr);assert.equal(result.stderr,'');}
});

test('an imported command remains synchronous and does not run its body; symlink entry semantics are explicit',t=>{
 const root=testScratch(t,'command-entry-import'),subject=join(root,'subject.mjs'),loader=join(root,'loader.cjs'),alias=join(root,'alias.mjs');
 const source=(realpath:boolean)=>`import {runAsCommand} from ${JSON.stringify(helper)};runAsCommand(import.meta.url,async()=>{process.stdout.write('ran');return 7;},{realpath:${realpath}});`;
 writeFileSync(subject,source(false));writeFileSync(loader,`require(${JSON.stringify(subject)});process.stdout.write('imported');`);symlinkSync(subject,alias);
 const imported=run(loader);assert.equal(imported.status,0,imported.stderr);assert.equal(imported.stdout,'imported');
 assert.equal(run(alias).stdout,'','ordinary commands retain their exact entry path');
 writeFileSync(subject,source(true));const followed=run(alias);assert.equal(followed.status,7,followed.stderr);assert.equal(followed.stdout,'ran');
});

test('the four oracle command libraries can be required synchronously',t=>{
 const root=testScratch(t,'oracle-command-import'),loader=join(root,'loader.cjs');
 const modules=['../differential/oracle-emit.ts','../differential/oracle-dependencies.ts','../differential/oracle-resolution.ts','../inputs/dependency-inputs.ts'].map(path=>new URL(path,import.meta.url).pathname);
 writeFileSync(loader,modules.map(path=>`require(${JSON.stringify(path)});`).join('\n')+`process.stdout.write('imported');`);
 const result=run(loader);assert.equal(result.status,0,result.stderr);assert.equal(result.stdout,'imported');
});

function lifetimeFixture(){
 const reports:string[]=[],exits:number[]=[];let fire=()=>{},arms=0,cancelled=0;
 const lifetime=new CommandLifetime({report:line=>reports.push(line),exit:code=>exits.push(code),arm:(callback,ms)=>{
  assert.equal(ms,COMMAND_CLOSE_MS);arms++;fire=callback;return()=>{cancelled++;};
 }});
 return {lifetime,reports,exits,fire:()=>fire(),get arms(){return arms;},get cancelled(){return cancelled;}};
}

test('one signal drain stops acquisition before retiring the worker and closing its broker',async()=>{
 const f=lifetimeFixture(),events:string[]=[];let open=true;
 f.lifetime.register('broker',{cancel:()=>events.push('stop accepting'),close:()=>{
  assert.ok(events.includes('retired'));open=false;events.push('broker closed');
 }});
 f.lifetime.register('worker',{cancel:()=>events.push('stop worker'),close:async()=>{
  assert.deepEqual(events,['stop accepting','stop worker']);
  await Promise.resolve();assert.equal(open,true,'the final retirement still has its reply transport');events.push('retired');
 }});
 const closed=f.lifetime.close(143,{kind:'signal',signal:'SIGTERM'});
 assert.equal(f.lifetime.close(0),closed);assert.equal(f.lifetime.close(130,{kind:'signal',signal:'SIGINT'}),closed);
 assert.equal(await closed,143);assert.deepEqual(events,['stop accepting','stop worker','retired','broker closed']);
 assert.equal(f.arms,1);assert.equal(f.cancelled,1);assert.deepEqual(f.reports,[]);
});

test('a closer registered during cancellation joins the same terminal drain',async()=>{
 const f=lifetimeFixture(),events:string[]=[];
 f.lifetime.register('outer',{cancel:()=>{
  f.lifetime.register('late worker',{cancel:()=>events.push('late stopped'),close:()=>{events.push('late closed');}});
 },close:()=>{events.push('outer closed');}});
 assert.equal(await f.lifetime.close(129,{kind:'signal',signal:'SIGHUP'}),129);
 assert.deepEqual(events,['late stopped','late closed','outer closed']);assert.equal(f.arms,1);
 assert.throws(()=>f.lifetime.register('too late',{close(){}}),/resource acquired after shutdown: too late/);
});

test('cleanup failures retain their names and do not erase an original command failure',async()=>{
 const f=lifetimeFixture();
 f.lifetime.register('broker',{close(){throw Error('broker failure');}});
 f.lifetime.register('worker',{cancel(){throw Error('cancel failure');},close(){throw Error('worker failure');}});
 assert.equal(await f.lifetime.close(7,{kind:'failure'}),7);
 assert.equal(f.reports.length,3);
 assert.match(f.reports[0]!,/worker cancellation: Error: cancel failure/);
 assert.match(f.reports[1]!,/worker: Error: worker failure/);assert.match(f.reports[2]!,/broker: Error: broker failure/);
});

test('a wedged closer spends one total bound and names the resources left',async()=>{
 const f=lifetimeFixture();
 f.lifetime.register('broker',{close(){assert.fail('a wedged worker has not retired');}});
 f.lifetime.register('worker',{close:()=>new Promise(()=>{})});
 const closed=f.lifetime.close(0);f.fire();assert.equal(await closed,2);
 assert.deepEqual(f.exits,[2]);assert.match(f.reports[0]!,/did not finish within 300000 ms; remaining: broker, worker/);
 assert.equal(f.lifetime.close(0),closed);f.fire();assert.deepEqual(f.exits,[2]);assert.equal(f.arms,1);
});

test('a synchronous close error still awaits the resource completion and retains both failures',async()=>{
 const f=lifetimeFixture();let complete!:(value:void)=>void,settled=false,started=false;
 const completed=new Promise<void>(resolve=>{complete=resolve;});
 f.lifetime.register('sampler',{close(){started=true;throw Error('final read failed');},closed:async()=>{
  assert.equal(started,true);await completed;throw Error('sampler exit failed');
 }});
 const closed=f.lifetime.close(0);void closed.then(()=>{settled=true;});
 await Promise.resolve();assert.equal(settled,false);complete();assert.equal(await closed,2);
 assert.equal(f.reports.length,2);assert.match(f.reports[0]!,/sampler: Error: final read failed/);
 assert.match(f.reports[1]!,/sampler completion: Error: sampler exit failed/);
});

test('normal and rejected command bodies await their named closers',t=>{
 const root=testScratch(t,'command-close-return');
 for(const failed of [false,true]){
  const file=join(root,String(failed)+'.mjs');
  writeFileSync(file,`import {runAsCommand,registerCommandCloser} from ${JSON.stringify(helper)};
runAsCommand(import.meta.url,()=>{registerCommandCloser('owned',{close:async()=>{await Promise.resolve();process.stdout.write('closed');${failed?"throw Error('cleanup failed');":''}}});${failed?"throw Error('body failed');":"process.stdout.write('body;');return 7;"}});`);
  const result=run(file);assert.equal(result.status,failed?1:7,result.stderr);
  assert.equal(result.stdout,failed?'closed':'body;closed');
  if(failed){assert.match(result.stderr,/Error: body failed/);assert.match(result.stderr,/command cleanup owned: Error: cleanup failed/);}
 }
});

test('an unsettled main drains its unref resource and decides exit13 only at actual exit',t=>{
 const root=testScratch(t,'command-pending-resource');
 for(const settled of [false,true]){
  const file=join(root,String(settled)+'.mjs');
  writeFileSync(file,`import {runAsCommand,registerCommandCloser} from ${JSON.stringify(helper)};
runAsCommand(import.meta.url,async()=>{
 registerCommandCloser('unref resource',{close:async()=>{await Promise.resolve();process.stdout.write('closed');}});
 ${settled?"await new Promise(resolve=>process.once('beforeExit',resolve));return 7;":"await new Promise(()=>{});"}
});`);
  const result=run(file);assert.equal(result.stdout,'closed');assert.equal(result.status,settled?7:13,result.stderr);
  if(settled)assert.equal(result.stderr,'');else assert.match(result.stderr,/main did not settle before the event loop drained/);
 }
});

test('a signal arriving during loop-drain cleanup outranks the unsettled-main status',t=>{
 const root=testScratch(t,'command-signal-during-drain');
 for(const [signal,status] of [['SIGINT',130],['SIGTERM',143],['SIGHUP',129]] as const){
  const file=join(root,signal+'.mjs');
  writeFileSync(file,`import {runAsCommand,registerCommandCloser} from ${JSON.stringify(helper)};
runAsCommand(import.meta.url,async()=>{
 registerCommandCloser('resource',{close:()=>{process.emit(${JSON.stringify(signal)});process.stdout.write('closed');}});
 await new Promise(()=>{});
});`);
  const result=run(file);assert.equal(result.status,status,result.stderr);assert.equal(result.stdout,'closed');assert.equal(result.stderr,'');
 }
});

for(const keepalive of [false,true])for(const [signal,status] of [['SIGTERM',143],['SIGINT',130],['SIGHUP',129],[undefined,0]] as const){
 if(keepalive&&!signal)continue;
 test(`a final synchronous phase preserves ${signal??'completion'} with keepalive ${keepalive}`,async t=>{
  const root=testScratch(t,'command-final-sync'),file=join(root,'subject.mjs');
  const barrier="const {readSync,writeSync}=require('node:fs');writeSync(1,'blocked\\n');readSync(0,Buffer.alloc(1),0,1,null);";
  writeFileSync(file,`import {spawnSync} from 'node:child_process';import {writeSync} from 'node:fs';
import {registerCommandCloser} from ${JSON.stringify(helper)};
const timer=${keepalive?'setInterval(()=>{},200)':'undefined'};
registerCommandCloser('final phase',{close:()=>{clearInterval(timer);writeSync(1,'closed\\n');}});
const result=spawnSync(process.execPath,['-e',${JSON.stringify(barrier)}],{stdio:'inherit'});
if(result.status!==0)throw Error('synchronous barrier failed: '+result.status);
`);
  const env=testEnvironment(),unit='nts-command-final-sync-'+randomUUID();
  const {child,ended,stopped}=startTestUnit(['--wait','--pipe','--collect','--unit='+unit,'-p','LimitCORE=0','--',
   'taskset','-c','0-3,6-31',process.execPath,file],{env,stdin:'pipe'});
  let output='',errors='';
  child.stdout.on('data',bytes=>output+=bytes);child.stderr.on('data',bytes=>errors+=bytes);
  try{
   await waitFor('the final spawnSync barrier',()=>output.includes('blocked\n'),{stopped});
   if(signal){
    const sent=testUserManager('systemctl', ['kill','--kill-whom=main','--signal='+signal,unit], { env });
    assert.equal(sent.status,0,sent.stderr);
   }
   child.stdin!.end('release\n');
   const {status:code}=await ended;
   assert.equal(output,'blocked\nclosed\n','the closer runs exactly once');
   assert.equal(code,status,errors);
  }finally{
   child.stdin!.end();testUserManager('systemctl', ['stop',unit], { env });await ended;
  }
 });
}

test('loop-drain completion preserves a command-owned exitCode',t=>{
 const root=testScratch(t,'command-drain-status'),file=join(root,'subject.mjs');
 writeFileSync(file,`import {writeSync} from 'node:fs';import {registerCommandCloser} from ${JSON.stringify(helper)};
registerCommandCloser('owned status',{close:()=>writeSync(1,'closed')});process.exitCode=3;`);
 const result=run(file);assert.equal(result.stdout,'closed');assert.equal(result.status,3,result.stderr);assert.equal(result.stderr,'');
});

test('explicit output completion drains reports and keeps its status while main remains pending',t=>{
 const root=testScratch(t,'command-explicit-completion');
 for(const status of [0,7]){
  const file=join(root,String(status)+'.mjs');
  writeFileSync(file,`import {runAsCommand,registerCommandCloser,exitAfterOutput} from ${JSON.stringify(helper)};
runAsCommand(import.meta.url,async()=>{
 registerCommandCloser('resource',{close:async()=>{await Promise.resolve();process.stdout.write('closed report');}});
 exitAfterOutput(${status});await new Promise(()=>{});
});`);
  const result=run(file);assert.equal(result.status,status,result.stderr);assert.equal(result.stdout,'closed report');assert.equal(result.stderr,'');
 }
});

test('explicit exits unwind nested guards and finally before the common drain and flush',t=>{
 const root=testScratch(t,'command-explicit-exit');
 for(const standalone of [false,true])for(const status of [0,7]){
  const file=join(root,String(standalone)+'-'+status+'.mjs');
  const body=`registerCommandCloser('owned',{close:async()=>{await Promise.resolve();process.stdout.write('closed;');}});
try{try{await Promise.resolve();exitCommand(${status});}catch(error){if(isCommandExit(error))throw error;process.stderr.write('ordinary error');return 99;}}
finally{process.stdout.write('unwound;');}`;
  const source=`import {runAsCommand,registerCommandCloser,exitCommand,isCommandExit} from ${JSON.stringify(helper)};
${standalone?body.replace('return 99;','process.exitCode=99;'):'runAsCommand(import.meta.url,async()=>{'+body+'});'}`;
  writeFileSync(file,source);const result=run(file);
  assert.equal(result.status,status,result.stderr);assert.equal(result.stdout,'unwound;closed;');assert.equal(result.stderr,'');
 }
});

test('a real SIGTERM keeps the broker alive for its worker retirement and exits 143',async t=>{
 const root=testScratch(t,'command-signal-retirement'),file=join(root,'subject.mjs'),ready=join(root,'ready.json'),done=join(root,'done.json');
 writeFileSync(file,`import assert from 'node:assert/strict';import {createServer,connect} from 'node:net';import {once} from 'node:events';
import {durableRecord} from ${JSON.stringify(new URL('./durable-record.ts',import.meta.url).href)};
import {runAsCommand,registerCommandCloser} from ${JSON.stringify(helper)};
runAsCommand(import.meta.url,async()=>{
 let accepting=true,retired=false;let cancel;const stop=new Promise(resolve=>{cancel=resolve;});
 const server=createServer(socket=>{socket.on('data',bytes=>{assert.equal(bytes.toString(),'retire');socket.end('retired');});});
 server.listen(0,'127.0.0.1');await once(server,'listening');
 registerCommandCloser('broker',{cancel:()=>{accepting=false;},close:async()=>{assert.equal(retired,true);server.close();await once(server,'close');}});
 const peer=connect(server.address().port,'127.0.0.1');await once(peer,'connect');
 registerCommandCloser('worker',{cancel:()=>cancel(),close:async()=>{
  assert.equal(accepting,false);peer.write('retire');assert.equal((await once(peer,'data'))[0].toString(),'retired');await once(peer,'close');retired=true;durableRecord(${JSON.stringify(done)},{retired});
 }});
 durableRecord(${JSON.stringify(ready)},{ready:true});await stop;
});`);
 const unit='nts-command-retirement-'+randomUUID();
 t.after(()=>testUserManager('systemctl', ['stop',unit], { env:testEnvironment() }));
 const {ended,stopped}=startTestUnit(['--wait','--pipe','--collect','--unit='+unit,'-p','LimitCORE=0','--','taskset','-c','0-3,6-31',process.execPath,file],{env:testEnvironment()});
 await waitFor('the retirement command to be ready',()=>existsSync(ready),{stopped});
 const sent=testUserManager('systemctl', ['kill','--signal=SIGTERM',unit], { env:testEnvironment() });assert.equal(sent.status,0,sent.stderr);
 const result=await ended;assert.equal(result.status,143,result.stdout+result.stderr);assert.deepEqual(JSON.parse(readFileSync(done,'utf8')),{retired:true});
});

test('browser cancellation after profile acquisition drains startup without launching a child',async t=>{
 const root=testScratch(t,'command-browser-startup'),subject=join(root,'subject.mjs');
 const browser=new URL('../chromium/browser.ts',import.meta.url);
 copyModuleClosure([relative(new URL('../..',import.meta.url).pathname,browser.pathname)],root);
 const staged=join(root,'tooling/chromium/browser.ts'),original=readFileSync(staged,'utf8');
 const boundary='  // Unix socket paths are short. Keep the private bus in a short, owned\n';
 assert.equal(original.split(boundary).length,2,'one private startup barrier after the closer registration');
 writeFileSync(staged,original.replace(boundary,`  await new Promise<void>(resolve=>{
    process.stdout.write(JSON.stringify({profile})+'\\n');
    process.stdin.once('data',()=>resolve());
  });\n`+boundary));
 const entry=pathToFileURL(join(root,'tooling/differential/command-entry/main.ts')).href;
 writeFileSync(subject,`import {runAsCommand} from ${JSON.stringify(entry)};
import {openPage} from ${JSON.stringify(pathToFileURL(staged).href)};
runAsCommand(import.meta.url,async()=>{
 process.once('SIGTERM',()=>process.stdout.write('signal observed\\n'));
 await openPage('/must-not-launch-before-cancellation','about:blank',{temporary:${JSON.stringify(root)}});
});`);
 const env=testEnvironment(),unit='nts-command-browser-'+randomUUID();
 const {child,ended,stopped}=startTestUnit(['--wait','--pipe','--collect','--unit='+unit,'-p','LimitCORE=0','--',
  'taskset','-c','0-3,6-31',process.execPath,subject],{env,stdin:'pipe'});
 let output='',errors='';
 child.stdout.on('data',bytes=>output+=bytes);child.stderr.on('data',bytes=>errors+=bytes);
 try{
  await waitFor('the browser profile acquisition',()=>output.includes('"profile"'),{stopped});
  const profile=(JSON.parse(output.trim()) as {profile:string}).profile;assert.ok(existsSync(profile));
  const sent=testUserManager('systemctl', ['kill','--signal=SIGTERM',unit], { env });assert.equal(sent.status,0,sent.stderr);
  await waitFor('the installed command signal handler',()=>output.includes('signal observed'),{stopped});
  assert.equal(stopped(),undefined,'startup remains owned while its private barrier is held');
  child.stdin!.end('release\n');
  assert.equal((await ended).status,143,errors);assert.equal(existsSync(profile),false);
  assert.match(errors,/Chromium launch cancelled before entry/);
  assert.doesNotMatch(errors,/must-not-launch-before-cancellation/);
 }finally{
  child.stdin!.end();testUserManager('systemctl', ['stop',unit], { env });await ended;
 }
});
