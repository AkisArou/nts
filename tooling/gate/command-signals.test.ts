import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {SourceFacts} from './source-facts.ts';
import {COMMAND_SIGNAL_OWNER,SIGNAL_SEND_OWNER,inspectCommandSignals,inspectSignalSends,inspectShellSignalSends} from './command-signals.ts';
import {inspectRecordPublications} from './test-readiness.ts';
import {shellCommands} from './shell-commands.ts';

const {API}=createRequire(import.meta.url)('typescript/sync') as typeof import('typescript/sync');
function sends(source:string,file='tooling/gate/subject.test.ts'){
  const api=new API(),lease=api.createSourceFile(file,source);
  try{return inspectSignalSends(new SourceFacts(file,source,lease.sourceFile));}
  finally{lease.dispose();api.close();}
}
/** The test-host audit's route for embedded scripts: the code a fixture writes. */
function generatedSends(source:string,file='tooling/gate/subject.test.ts'){
  const api=new API(),lease=api.createSourceFile(file,source),found:string[]=[];
  try{inspectRecordPublications(file,source,api,new SourceFacts(file,source,lease.sourceFile),(_text,tree,offset)=>{found.push(...inspectSignalSends(tree,offset));});return found;}
  finally{lease.dispose();api.close();}
}
const shellSends=(source:string)=>inspectShellSignalSends('tooling/gate/subject.sh',source,shellCommands(source));
function inspect(source:string,file='tooling/gate/subject.ts'){
  const api=new API(),lease=api.createSourceFile(file,source);
  try{return inspectCommandSignals(new SourceFacts(file,source,lease.sourceFile));}
  finally{lease.dispose();api.close();}
}

test('only the command entry may install process signals, including dynamic events',()=>{
  for(const method of ['on','once','addListener','prependListener','prependOnceListener']){
    const source=`process.${method}('SIGTERM',()=>{});`;
    assert.match(inspect(source)[0]!,/process signal SIGTERM must be owned by/);
    assert.deepEqual(inspect(source,COMMAND_SIGNAL_OWNER),[]);
  }
  assert.match(inspect('process.on(event,handler);')[0]!,/process signal <dynamic>/);
  assert.match(inspect('process[method](event,handler);')[0]!,/process signal <dynamic>/);
});

test('process and events aliases, imports, globals and detached methods keep ownership',()=>{
  for(const source of [
    `import proc from 'node:process';proc.once('SIGINT',()=>{});`,
    `import * as proc from 'node:process';proc['on']('SIGHUP',()=>{});`,
    `import {on as listen} from 'node:process';listen('SIGTERM',()=>{});`,
    `const proc=process;const {once:listen}=proc;listen('SIGTERM',()=>{});`,
    `const proc=require('node:process');proc.on('SIGTERM',()=>{});`,
    `globalThis.process.on('SIGTERM',()=>{});global.process.once('SIGINT',()=>{});`,
    `import {once as listen} from 'node:events';listen(process,'SIGTERM');`,
    `const events=require('node:events');events.on(process,'SIGHUP');`,
    `const listen=process.once;listen.call(process,'SIGTERM',()=>{});`,
    `process.on.apply(process,['SIGTERM',()=>{}]);`,
    `process.on.apply(process,unknownArguments);`,
    `const listen=process.on.bind(process);listen('SIGTERM',()=>{});`,
    `const listen=process.on.bind(process,'SIGTERM');listen(()=>{});`,
    `const first=process.on.bind(process);const second=first.bind(process);second.apply(null,['SIGTERM',()=>{}]);`,
    `import {once} from 'node:events';const listen=once.bind(null,process);listen('SIGTERM');`,
  ])assert.ok(inspect(source).length,source);
});

test('non-signal observations, lexical shadows and fixture source strings are not shutdown owners',()=>{
  assert.deepEqual(inspect(`
process.on('exit',()=>{});process.once('beforeExit',()=>{});process.on('message',()=>{});
function local(process:unknown){process.on('SIGTERM',handler);}
function other(){const process={on(){}};process.on('SIGTERM',handler);}
function globalShadow(globalThis:unknown){globalThis.process.on('SIGTERM',handler);}
const fixture="process.on('SIGTERM',()=>process.exit(0))";
const events={once(){}};events.once(process,'SIGTERM');
const observe=process.on.bind(process,'message');observe(handler);
process.on.apply(process,['warning',handler]);
`),[]);
});

test('resource owners transfer explicit exits and preserve them through every catch',()=>{
 const imports=`import {registerCommandCloser,exitCommand,isCommandExit} from '../differential/command-entry/main.ts';`;
 assert.match(inspect(imports+`registerCommandCloser('resource',{close(){}});process.exit(7);`)[0]!,/process.exit bypasses command resources/);
 assert.deepEqual(inspect('process.exit(7);'),[],'a resource-free immediate exit retains its contract');
 assert.match(inspect(imports+`registerCommandCloser('resource',{close(){}});try{exitCommand(7);}catch(error){console.error(error);}`)[0]!,/must rethrow isCommandExit/);
 assert.deepEqual(inspect(imports+`registerCommandCloser('resource',{close(){}});try{exitCommand(7);}catch(error){if(isCommandExit(error))throw error;console.error(error);}`),[]);
 assert.match(inspect(imports+`registerCommandCloser('resource',{close(){}});try{exitCommand(7);}catch(error){isCommandExit(error);console.error(error);}`)[0]!,/must rethrow isCommandExit/);
});

// #1288: the fake compiler that killed the user manager. Its parent had died,
// so process.ppid named systemd --user.
const CULPRIT=`import {writeFileSync} from 'node:fs';
writeFileSync(join(bins,arm),\`#!\${process.execPath}
const project=process.argv.at(-1);
if(project===\${JSON.stringify(CRASHED)})process.kill(process.ppid,'SIGKILL');
\`,{mode:0o755});`;

test("the planted fixture line that killed the user manager is refused, in the test and in the script it writes",()=>{
  const root=sends(CULPRIT);
  assert.equal(root.length,1,root.join('\n'));
  assert.match(root[0]!,/^tooling\/gate\/subject\.test\.ts:2: a fixture string kills a parent; signals to another process go through tooling\/gate\/process-group\.ts/);
  const written=generatedSends(CULPRIT);
  assert.equal(written.length,1,written.join('\n'));
  assert.match(written[0]!,/subject\.test\.ts:4: process\.kill aims at another process.*process\.kill\(process\.ppid,'SIGKILL'\)/);
});

test('every reach of process.kill at another process is refused, naming the owner',()=>{
  for(const source of [
    `process.kill(process.ppid,'SIGKILL');`,
    `process.kill(pid,'SIGTERM');`,
    `process.kill(-group,'SIGKILL');`,
    `process.kill(pid);`,
    `globalThis.process.kill(928,'SIGKILL');`,
    `global.process['kill'](process.ppid,'SIGKILL');`,
    `import proc from 'node:process';proc.kill(proc.ppid,'SIGKILL');`,
    `import {kill} from 'node:process';kill(pid,'SIGKILL');`,
    `require('node:process').kill(pid,'SIGKILL');`,
    `const {kill}=process;kill(pid,'SIGTERM');`,
    `const zero=0;process.kill(pid,zero);`,
    `process.kill(pid,Number('0'));`,
  ]){
    const found=sends(source);
    assert.equal(found.length,1,source+'\n'+found.join('\n'));
    assert.match(found[0]!,/process\.kill aims at another process; signals to another process go through tooling\/gate\/process-group\.ts/,source);
  }
  for(const source of [
    `const k=process.kill;k(pid,'SIGTERM');`,
    `process.kill.call(process,pid,'SIGKILL');`,
    `process.kill.apply(process,[pid,'SIGKILL']);`,
    `const k=process.kill.bind(process);k(process.ppid,'SIGKILL');`,
    `run(globalThis.process.kill);`,
  ])assert.ok(sends(source).some(line=>/process\.kill is used as a value/.test(line)),source);
  assert.match(sends(`const key='kill';process[key+''](pid,'SIGKILL');`).join('\n'),/a dynamic process member call cannot be certified/);
});

test('a shadowed process cannot make another process look like this one',()=>{
  const found=sends(`const process={pid:globalThis.process.ppid,kill:globalThis.process.kill};process.kill(process.pid,'SIGKILL');`);
  assert.ok(found.some(line=>/a local binding named process is not the real process/.test(line)),found.join('\n'));
  assert.ok(found.some(line=>/process\.kill is used as a value/.test(line)),found.join('\n'));
  assert.ok(sends(`function stop(process:{pid:number}){process.kill;globalThis.process.kill(process.pid,'SIGKILL');}`).some(line=>/not the real process/.test(line)));
  assert.ok(sends(`const process=globalThis.process.ppid;globalThis.process.kill(process,'SIGKILL');`).some(line=>/not the real process/.test(line)));
  for(const real of [`import process from 'node:process';process.kill(process.pid,'SIGKILL');`,`const process=require('node:process');process.kill(process.pid,'SIGKILL');`,`const process=globalThis.process;process.kill(process.pid,'SIGKILL');`])
    assert.deepEqual(sends(real),[],real);
});

test('a spawned kill binary and a manager unit stop are refused; owned unit stops are not',()=>{
  for(const source of [
    `import {spawnSync} from 'node:child_process';spawnSync('kill',['-9',String(process.ppid)]);`,
    `import {execFileSync} from 'node:child_process';execFileSync('/usr/bin/kill',['-TERM',String(pid)]);`,
    `import cp from 'node:child_process';cp.spawn('pkill',['-f','nts']);`,
    `import {spawn} from 'node:child_process';spawn('killall',['node']);`,
    `const killer='kill';observedSpawnSync(killer,['-9','928']);`,
  ])assert.match(sends(source).join('\n'),/a spawned \S+ binary/,source);
  assert.match(sends(`import {execSync} from 'node:child_process';execSync('kill -9 $PPID');`).join('\n'),/kill aims at \$PPID, which this script did not assign from \$!/);
  assert.match(sends(`testUserManager('systemctl',['--user','kill','--signal=SIGKILL','init.scope']);`).join('\n'),/systemctl kill of init\.scope/);
  assert.match(sends(`import {execFileSync} from 'node:child_process';execFileSync('systemctl',['--user','stop','user@1000.service']);`).join('\n'),/systemctl stop of user@1000\.service/);
  assert.deepEqual(sends(`testUserManager('systemctl',['kill','--kill-whom=main','--signal=SIGTERM',unit]);testUserManager('systemctl',['stop',unit]);ctl('kill','--signal=SIGKILL',unit);changedCompiler('kill');`),[]);
});

test('this process, a literal zero probe, child handles and the owner itself are accepted',()=>{
  assert.deepEqual(sends(`
process.kill(process.pid,'SIGKILL');process.kill(process.pid,result.signal);
process.kill(pid,0);process.kill(Number(text),0);hostProcess.kill;
child.kill('SIGKILL');spawned.kill();
const fixture="process.on('SIGTERM',()=>process.exit(0))";
`),[]);
  assert.deepEqual(sends(`process.kill(-pid,signal);process.kill(process.ppid,'SIGKILL');`,SIGNAL_SEND_OWNER),[]);
});

test('shell kills reach only this shell or a child it captured',()=>{
  for(const source of ['kill -9 $PPID','kill -TERM "${PPID}"','kill -9 928','kill -- -1','kill $(pgrep node)','kill -s KILL `cat pid`','pkill -f nts','killall node','/bin/kill -TERM 1','systemctl --user kill init.scope','systemctl stop user@1000.service'])
    assert.equal(shellSends(source).length,1,source+'\n'+shellSends(source).join('\n'));
  for(const source of ['kill -TERM $$','kill -KILL "$$"','kill $!','kill -l','kill -0 "$holder"','kill -s 0 928','systemctl --user stop "$unit"','systemctl --user kill nts-gate-run.service','systemctl --user stop nts-ragentjob-x1.slice'])
    assert.deepEqual(shellSends(source),[],source);
});

test('a shell kill through a variable needs that variable to hold a child the script started',()=>{
  // A variable is a child only when this script assigned it from $!.
  const parent=shellSends('p=$PPID; kill -9 $p');
  assert.equal(parent.length,1,parent.join('\n'));
  assert.match(parent[0]!,/^tooling\/gate\/subject\.sh:1: kill aims at \$p, which this script did not assign from \$!; signals to another process go through tooling\/gate\/process-group\.ts/);
  assert.match(shellSends('kill -9 "$parent"').join('\n'),/kill aims at \$parent, which this script did not assign from \$!/);
  assert.match(shellSends('child=$PPID\nkill -TERM -- "-$child"').join('\n'),/kill aims at \$child, which this script did not assign from \$!/);
  for(const source of ['worker & pid=$!; kill "$pid"','server &\nalpn_server=$!\nkill "$alpn_server" 2>/dev/null || true','child=\nsetsid sh -c payload &\n    child=$!\nkill -TERM -- "-$child"','worker & p="${!}"; kill "${p}"'])
    assert.deepEqual(shellSends(source),[],source);
  // An unquoted brace expansion is a word the shell reader cannot certify.
  assert.equal(shellSends('worker & p=$!; kill ${p}').length,1);
});

test('a shell kill run through exec or execSync with a template is checked with its substitutions',()=>{
  for(const source of [
    'import {execSync} from \'node:child_process\';execSync(`kill -9 ${process.ppid}`);',
    'import {execSync} from \'node:child_process\';execSync(`kill -9 ${pid}`);',
    'import {exec} from \'node:child_process\';exec(`timeout 5 kill -TERM ${target}`,done);',
  ]){
    const found=sends(source);
    assert.ok(found.some(line=>/kill aims at "__fixture_expression", not this shell or a child it captured/.test(line)),source+'\n'+found.join('\n'));
  }
  // The parent fallback reads a substitution's source too.
  assert.ok(sends('const line=`kill -9 ${process.ppid}`;').some(line=>/a fixture string kills a parent/.test(line)));
  assert.deepEqual(sends('import {execSync} from \'node:child_process\';execSync(`kill -TERM ${"$$"}`);'),[]);
});

test('a kill behind a prefix is the kill it runs',()=>{
  for(const source of ['env kill -9 $PPID','timeout 5 kill -9 $PPID','nohup kill -9 "$PPID"','setsid -f kill -9 1','sudo -u root kill -9 1','nice -n 5 taskset -c 0-3 kill -9 928','systemd-run --user --unit=x kill -9 928','env FOO=1 timeout -s KILL 5 pkill -f nts'])
    assert.equal(shellSends(source).length,1,source+'\n'+shellSends(source).join('\n'));
  assert.match(shellSends('echo $PPID | xargs kill -9').join('\n'),/kill takes its targets from xargs input/);
  assert.match(shellSends('find . -name pid | xargs -n 1 kill').join('\n'),/kill takes its targets from xargs input/);
  assert.match(shellSends('env systemctl --user kill app.slice').join('\n'),/systemctl kill of app\.slice/);
  for(const source of ['worker & pid=$!; timeout 5 kill -TERM "$pid"','env LC_ALL=C kill -TERM $$','nohup node run.mjs &'])
    assert.deepEqual(shellSends(source),[],source);
  for(const source of [
    `import {spawnSync} from 'node:child_process';spawnSync('env',['kill','-9',String(pid)]);`,
    `import {spawnSync} from 'node:child_process';spawnSync('timeout',['5','kill','-9',String(pid)]);`,
    `import {spawnSync} from 'node:child_process';spawnSync('setsid',['kill','-9',String(pid)]);`,
    `import {spawnSync} from 'node:child_process';spawnSync('systemd-run',['--user','kill','-9',String(pid)]);`,
    `import {spawnSync} from 'node:child_process';spawnSync('/usr/bin/env',['FOO=1','nohup','pkill','-f','x']);`,
  ])assert.match(sends(source).join('\n'),/a spawned (?:kill|pkill) binary/,source);
  assert.match(sends(`import {spawnSync} from 'node:child_process';spawnSync('env',['systemctl','--user','kill','app.slice']);`).join('\n'),/systemctl kill of app\.slice/);
  assert.deepEqual(sends(`import {spawnSync} from 'node:child_process';spawnSync('timeout',['5','node','run.mjs']);spawnSync('systemd-run',['--user','--unit=nts-x','node','kill.mjs']);`),[]);
});

test('a captured child stays captured only when nothing else is ever assigned to it',()=>{
  assert.match(shellSends('worker & p=$!\np=$PPID\nkill -9 "$p"').join('\n'),/kill aims at \$p, which this script did not assign from \$!/);
  assert.match(shellSends('start() { worker & p=$!; }\np=$(cat pidfile)\nstop() { kill "$p"; }').join('\n'),/kill aims at \$p/);
  assert.deepEqual(shellSends('child=\nstop() { kill -TERM -- "-$child"; }\nsetsid worker &\nchild=$!'),[]);
});

test('systemctl kill and stop refuse every slice outside the gate\'s nts-* slices',()=>{
  for(const unit of ['app.slice','session.slice','background.slice','-.slice','user.slice','system.slice','user-1000.slice','a-new-user.slice']){
    assert.match(shellSends(`systemctl --user kill ${unit}`).join('\n'),new RegExp(`systemctl kill of ${unit.replace(/[.]/g,'\\.')}, which holds the user manager, a session or work outside nts-\\*`),unit);
    assert.match(sends(`testUserManager('systemctl',['--user','stop','${unit}']);`).join('\n'),/systemctl stop of/,unit);
  }
  assert.deepEqual(shellSends('systemctl --user stop nts-full-check.slice nts-1288-tests.service'),[]);
});
