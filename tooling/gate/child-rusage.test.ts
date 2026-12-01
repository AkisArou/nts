import assert from 'node:assert/strict';
import {chmodSync,readFileSync,rmSync,writeFileSync} from 'node:fs';
import {spawn,spawnSync} from 'node:child_process';
import {test} from 'node:test';
import {observedSpawnSync,prepareChildObserver,readChildUsage,type ChildUsage} from './child-rusage.ts';
import {newTestScratch} from './test-scratch.ts';
import {fixtureEnvironment} from './test-environment.ts';
import {waitFor} from './test-wait.ts';

test('the waited-child observer preserves streams, failure status, signals and launch errors',t=>{
  const root=newTestScratch('waited-child-rusage');t.after(()=>rmSync(root,{recursive:true,force:true}));
  const env=fixtureEnvironment(t),prepared=prepareChildObserver(root,env);assert.equal(prepared.error,undefined);assert.ok(prepared.observer);
  const rows:ChildUsage[]=[],record=(row:ChildUsage|undefined,error?:string)=>{assert.equal(error,undefined);assert.ok(row);rows.push(row);};
  const options={env,encoding:'utf8' as const};
  const failed=observedSpawnSync('sh',['-c','printf original; printf diagnostic >&2; exit 7'],options,prepared.observer,record);
  assert.equal(failed.stdout,'original');assert.equal(failed.stderr,'diagnostic');assert.equal(failed.status,7);
  assert.equal(rows.at(-1)?.exit,7);assert.ok(rows.at(-1)!.user_s+rows.at(-1)!.sys_s>0);
  const stopped=observedSpawnSync('sh',['-c','kill -TERM $$'],options,prepared.observer,record);
  assert.equal(stopped.signal,'SIGTERM');assert.equal(rows.at(-1)?.signal,15);
  const missing=observedSpawnSync(root+'/absent',[],options,prepared.observer,record);
  assert.equal((missing.error as NodeJS.ErrnoException)?.code,'ENOENT');assert.equal(missing.status,null);
  assert.equal(rows.at(-1)?.pid,0,'a failed spawn has no entered child');
  const exit127=observedSpawnSync('sh',['-c','exit 127'],options,prepared.observer,record);
  assert.equal(exit127.error,undefined);assert.equal(exit127.status,127);assert.ok(rows.at(-1)!.pid>0);
  assert.ok(rows.every(row=>row.cpu_measure==='wait4-rusage-v1'));
  let unmeasured:string|undefined;
  const noReport=observedSpawnSync('sh',['-c','printf preserved; exit 7'],options,{...prepared.observer,directory:root+'/absent'},(row,error)=>{
    assert.equal(row,undefined);unmeasured=error;
  });
  assert.equal(noReport.stdout,'preserved');assert.equal(noReport.status,7);assert.match(unmeasured??'',/ENOENT/,'missing telemetry does not invent a measured zero or replace the child result');
});

test('private waited accounting cannot consume the product output buffer',t=>{
  const root=newTestScratch('waited-child-buffer');t.after(()=>rmSync(root,{recursive:true,force:true}));
  const env=fixtureEnvironment(t),prepared=prepareChildObserver(root,env);assert.ok(prepared.observer,prepared.error??'the observer compiled');
  const options={env,encoding:'utf8' as const,maxBuffer:10};
  const ordinary=spawnSync('sh',['-c','printf 1234567890'],options);
  const observed=observedSpawnSync('sh',['-c','printf 1234567890'],options,prepared.observer,(row,error)=>{assert.equal(error,undefined);assert.ok(row);});
  assert.equal(ordinary.error,undefined);assert.equal(observed.error,undefined);
  assert.deepEqual({stdout:observed.stdout,stderr:observed.stderr,status:observed.status,signal:observed.signal},
    {stdout:ordinary.stdout,stderr:ordinary.stderr,status:ordinary.status,signal:ordinary.signal});
});

test('an executable text fallback runs once with unchanged input and named missing accounting',t=>{
  const root=newTestScratch('waited-child-text');t.after(()=>rmSync(root,{recursive:true,force:true}));
  const env=fixtureEnvironment(t),prepared=prepareChildObserver(root,env);assert.ok(prepared.observer,prepared.error??'the observer compiled');
  const script=root+'/plain-script',calls=root+'/calls';
  writeFileSync(script,'printf x >> "$1"\nprintf accepted\ncat\n');chmodSync(script,0o700);
  const options={env,encoding:'utf8' as const,input:'input',maxBuffer:64};
  const ordinary=spawnSync(script,[calls],options);assert.equal(readFileSync(calls,'utf8'),'x');
  const missing:string[]=[];
  const observed=observedSpawnSync(script,[calls],options,prepared.observer,(row,error)=>{assert.equal(row,undefined);assert.ok(error);missing.push(error);});
  assert.equal(readFileSync(calls,'utf8'),'xx','each invocation executes its script exactly once');
  assert.equal(observed.error,undefined);assert.equal(observed.stdout,'acceptedinput');
  assert.deepEqual({stdout:observed.stdout,stderr:observed.stderr,status:observed.status,signal:observed.signal},
    {stdout:ordinary.stdout,stderr:ordinary.stderr,status:ordinary.status,signal:ordinary.signal});
  assert.equal(missing.length,1);assert.match(missing[0]!,/ENOEXEC before entry.*without waited rusage/);
});

test('cancellation reaches the exact waited child after observed readiness',async t=>{
  const root=newTestScratch('waited-child-cancellation');t.after(()=>rmSync(root,{recursive:true,force:true}));
  const env=fixtureEnvironment(t),prepared=prepareChildObserver(root,env);assert.ok(prepared.observer,prepared.error??'the private observer was compiled');
  const report=root+'/cancelled.json',child=spawn(prepared.observer.binary,[report,'--','sh','-c','printf ready; exec cat'],{env,stdio:['pipe','pipe','pipe']});
  let output='',closed:{status:number|null;signal:NodeJS.Signals|null}|undefined,launchError:Error|undefined;
  child.stdout.on('data',part=>{output+=part;});child.stderr.resume();
  child.on('error',error=>{launchError=error;});child.on('close',(status,signal)=>{closed={status,signal};});
  try{
    await waitFor('waited child readiness',()=>output==='ready',{stopped:()=>launchError?.message??(closed?'child exited before readiness':undefined)});
    child.kill('SIGTERM');
    await waitFor('cancelled waited child exit',()=>closed!==undefined);
    assert.deepEqual(closed,{status:null,signal:'SIGTERM'});
    assert.equal(readChildUsage(JSON.parse(readFileSync(report,'utf8'))).signal,15);
  }finally{
    // EOF lets cat leave even if forwarding is broken, so a failing control
    // cannot leave a spinning child or require a time window for cleanup.
    child.stdin.end();if(!closed)await waitFor('waited child cleanup',()=>closed!==undefined);
  }
});

test('malformed or missing child accounting cannot become a measured zero',()=>{
  for(const value of [undefined,{}, {version:1,cpu_measure:'wait4-rusage-v1',pid:1,wall_s:0,user_s:-1,sys_s:0,exit:0,signal:0,exec_errno:0},
    {version:1,cpu_measure:'wait4-rusage-v1',pid:0,wall_s:0,user_s:0,sys_s:0,exit:0,signal:0,exec_errno:0}])
    assert.throws(()=>readChildUsage(value),/phase observation/);
});

test('mirroring a crashed child does not start the core-dump handler a second time',async t=>{
  const root=newTestScratch('waited-child-core-handler');t.after(()=>rmSync(root,{recursive:true,force:true}));
  const env=fixtureEnvironment(t),prepared=prepareChildObserver(root,env);assert.ok(prepared.observer,prepared.error??'the observer compiled');
  // This machine's core_pattern is a pipe to systemd-coredump, which starts
  // for every core signal whatever RLIMIT_CORE says, so each crash below is
  // journaled even at limit 0. The control requires that wiring.
  const journal=(args:string[])=>{
    const read=spawnSync('journalctl',['--no-pager','-q','SYSLOG_IDENTIFIER=systemd-coredump',...args],{env,encoding:'utf8'});
    assert.equal(read.status,0,read.stderr);return read.stdout;
  };
  const cursor=/^-- cursor: (.+)$/m.exec(journal(['-n','0','--show-cursor']))?.[1];
  const journaled=(field:string,value:string)=>
    journal(['-o','cat','--output-fields=MESSAGE',...(cursor?[`--after-cursor=${cursor}`]:[]),`${field}=${value}`]).trim().length>0;
  const crash=['sh',['-c','ulimit -c 0; kill -ABRT $$']] as const;
  const report=root+'/crash.json',observed=spawnSync(prepared.observer.binary,[report,'--',crash[0],...crash[1]],{env,encoding:'utf8'});
  assert.equal(observed.signal,'SIGABRT','the observer keeps the child\'s death by signal');
  const child=readChildUsage(JSON.parse(readFileSync(report,'utf8')));assert.equal(child.signal,6);
  // A later crash of the test's own: once the handler has journaled it, the
  // observer's earlier death would have been journaled too.
  const marker=spawnSync(crash[0],crash[1],{env,encoding:'utf8'});assert.equal(marker.signal,'SIGABRT');
  await waitFor('the child\'s core-dump handler entry',()=>journaled('COREDUMP_PID',String(child.pid)));
  await waitFor('the later crash\'s core-dump handler entry',()=>journaled('COREDUMP_PID',String(marker.pid)));
  assert.equal(journaled('COREDUMP_EXE',prepared.observer.binary),false,'the observer mirrored the signal without a core-dump handler entry of its own');
});
