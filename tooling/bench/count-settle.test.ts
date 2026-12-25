import assert from 'node:assert/strict';
import test from 'node:test';
import {spawn,spawnSync,type ChildProcess} from 'node:child_process';
import {chmodSync,closeSync,constants,existsSync,mkdirSync,openSync,readFileSync,readSync,renameSync,rmSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {durableRecord} from '../gate/durable-record.ts';
import {gitArguments} from '../gate/git-arguments/main.ts';
import {copyModuleClosure} from '../gate/module-closure-fixture.ts';
import {testEnvironment} from '../gate/test-environment.ts';
import {testScratch} from '../gate/test-scratch.ts';
import {checkTable,citeCommits,parseSettleSpec,promote,promotion,readSettleTable,readStore,recordedSettle,SETTLE_PROTOCOL,settleIdentity,writeSettle,type SettleSpec} from './count-settle.ts';

const protocol=readFileSync(SETTLE_PROTOCOL);
/**
 * A row's counted process as two trees would build it: an engine, and a
 * workspace whose generated entry names its own absolute path, as
 * host-columns.ts's entry imports its timer.
 */
const host=(model='Test CPU @ 1.00GHz')=>({cpuModel:()=>model});
/** A promotion whose citations a test does not exercise. */
const uncited=()=>{};
function tree(t:Parameters<typeof testScratch>[0],name:string,engine='engine 1.0\n',source='export const work = 1;\n'){
  const root=testScratch(t,'count-settle-'+name),out=join(root,'target/bench'),workspace=join(out,'row.workspace');
  mkdirSync(join(workspace,'src'),{recursive:true});
  writeFileSync(join(workspace,'entry.ts'),`import {measure} from ${JSON.stringify(join(workspace,'timer.ts'))};\n`);
  writeFileSync(join(workspace,'timer.ts'),'export function measure() {}\n');
  writeFileSync(join(workspace,'src/case.ts'),source);
  const program=join(root,'engine');writeFileSync(program,engine);chmodSync(program,0o755);
  const spec:SettleSpec={store:join(out,'count-settle'),row:'row',column:'node',files:{workspace},paths:{root,out},counted_at:{commit:'a'.repeat(40)}};
  const args=['--flag',join(workspace,'entry.ts'),'42'];
  return {root,out,workspace,program,spec,args,identity:(bytes=protocol,cpu=host())=>settleIdentity(spec,program,args,workspace,{PATH:'/usr/bin'},cpu,bytes)};
}

test('one content at two paths is one identity: the checkout, build directory and workspace are abstracted',t=>{
  const a=tree(t,'a'),b=tree(t,'b');
  assert.notEqual(a.workspace,b.workspace);
  assert.equal(a.identity().identity,b.identity().identity);
  assert.deepEqual(a.identity().parts.argv,['--flag','<workspace>/entry.ts','42']);
  assert.equal(a.identity().parts.cwd,'<workspace>');
});

test('a changed engine, source, argument, column, CPU model or count driver is another identity, so its point goes stale',t=>{
  const base=tree(t,'base').identity();
  // The comparator-version control: only the engine's bytes differ.
  const engine=tree(t,'engine','engine 1.1\n').identity();
  assert.notEqual(engine.identity,base.identity);assert.notEqual(engine.parts.program,base.parts.program);
  assert.deepEqual({...engine.parts,program:base.parts.program},base.parts,'only the program part moved');
  const source=tree(t,'source',undefined,'export const work = 2;\n').identity();
  assert.notEqual(source.identity,base.identity);assert.notEqual(source.parts.files.workspace,base.parts.files.workspace);
  const argued=tree(t,'argued');argued.args[2]='43';
  assert.notEqual(argued.identity().identity,base.identity);
  const column=tree(t,'column');column.spec.column='Bun JIT';
  assert.notEqual(column.identity().identity,base.identity);
  assert.notEqual(tree(t,'driver').identity(Buffer.concat([protocol,Buffer.from('\n')])).identity,base.identity);
  const cpu=tree(t,'cpu').identity(protocol,host('Other CPU @ 2.00GHz'));
  assert.notEqual(cpu.identity,base.identity);assert.equal(cpu.parts.cpu,'Other CPU @ 2.00GHz');
});

test('a dynamic program\'s identity holds the libraries it links, outside its declared files',t=>{
  const cell=tree(t,'libraries');
  const linked=settleIdentity(cell.spec,process.execPath,cell.args,cell.workspace,{PATH:'/usr/bin'},host(),protocol);
  assert.ok(Object.keys(linked.parts.libraries).some(library=>/\/libc\.so\.6$/.test(library)),JSON.stringify(linked.parts.libraries));
  assert.ok(Object.values(linked.parts.libraries).every(digest=>/^[a-f0-9]{64}$/.test(digest)));
  assert.deepEqual(cell.identity().parts.libraries,{},'a script links nothing');
});

test('a JIT cell reads its own store first, then the committed table, and a count writes only its store',t=>{
  const cell=tree(t,'lookup'),{identity}=cell.identity(),table=join(cell.root,'table.json');
  assert.equal(recordedSettle(cell.spec,identity,table),undefined,'a miss');
  writeFileSync(table,JSON.stringify({version:1,protocol:'0'.repeat(64),provenance:{},rows:[
    {row:'row',column:'node',identity,warmup:100,reps:10,per_operation_instructions:5,reach_limited:false,commit:'c'.repeat(40),measured_at:'2026-12-23T00:00:00.000Z'}]}));
  const before=readFileSync(table,'utf8');
  assert.deepEqual(recordedSettle(cell.spec,identity,table),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false,source:'table'});
  writeSettle(cell.spec,cell.identity(),{warmup:200,reps:20,per_operation_instructions:6,reach_limited:false});
  assert.deepEqual(recordedSettle(cell.spec,identity,table),{warmup:200,reps:20,per_operation_instructions:6,reach_limited:false,source:'store'});
  assert.equal(readFileSync(table,'utf8'),before,'the committed table is untouched');
  const stored=join(cell.spec.store,identity+'.json'),point=JSON.parse(readFileSync(stored,'utf8'));
  writeFileSync(stored,JSON.stringify({...point,parts:{...point.parts,row:'other'}}));
  assert.throws(()=>recordedSettle(cell.spec,identity,table),/identity is not its parts'/);
});

test('--record promotes the newest point of each row and column, keeps the rest, and refuses another driver\'s',t=>{
  const cell=tree(t,'promote'),other=tree(t,'promote-other'),output=join(cell.root,'record.json');
  other.spec.row='other';other.spec.store=cell.spec.store;
  writeSettle(cell.spec,cell.identity(),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false},new Date('2026-12-23T00:00:00Z'));
  writeSettle(other.spec,other.identity(),{warmup:300,reps:30,per_operation_instructions:7,reach_limited:false},new Date('2026-12-23T00:00:00Z'));
  const record=(store:string,driver=protocol)=>promote(store,host(),output,{cite:uncited,protocol:driver,now:new Date('2026-12-25T00:00:00Z')}).table;
  const first=record(cell.spec.store);
  assert.deepEqual(first.rows.map(row=>[row.row,row.warmup]),[['other',300],['row',100]]);
  // A newer point for one cell, under a changed engine, replaces only its row.
  const changed=tree(t,'promote-engine','engine 2\n');changed.spec.store=join(cell.root,'second-store');changed.spec.counted_at={commit:'b'.repeat(40)};
  writeSettle(changed.spec,changed.identity(),{warmup:150,reps:10,per_operation_instructions:4,reach_limited:false},new Date('2026-12-24T00:00:00Z'));
  const second=record(changed.spec.store);
  assert.deepEqual(second.rows.map(row=>[row.row,row.warmup,row.commit[0]]),[['other',300,'a'],['row',150,'b']]);
  assert.deepEqual(readSettleTable(output),second);
  assert.equal(second.provenance.tool,'tooling/bench/count-settle.ts --record');assert.equal(second.provenance.cpu_model,'Test CPU @ 1.00GHz');
  assert.deepEqual(second.provenance.commits,['b'.repeat(40)]);
  assert.throws(()=>record(cell.spec.store,Buffer.from('another driver')),/holds no settle point from this count driver \([a-f0-9]{64}\): its 2 are from another/);
});

test('--record names each row\'s own commit from a store reused across commits, and leaves a point counted at none',t=>{
  // fib's node point, counted at one commit, stays in the build directory's
  // store while a later count at another commit adds a row: each row names
  // the commit its own point was counted at, never the later one's.
  const fib=tree(t,'reused-fib'),later=tree(t,'reused-later'),dirty=tree(t,'reused-dirty'),output=join(fib.root,'record.json');
  later.spec.row='awfy-towers';later.spec.store=fib.spec.store;later.spec.counted_at={commit:'c'.repeat(40)};
  dirty.spec.row='awfy-cd';dirty.spec.store=fib.spec.store;dirty.spec.counted_at={commit:null,why:'the checkout differs from cccccccccccc at tooling/bench/count-driver.ts'};
  writeSettle(fib.spec,fib.identity(),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false},new Date('2026-12-23T00:00:00Z'));
  writeSettle(later.spec,later.identity(),{warmup:200,reps:20,per_operation_instructions:6,reach_limited:false},new Date('2026-12-24T00:00:00Z'));
  writeSettle(dirty.spec,dirty.identity(),{warmup:300,reps:30,per_operation_instructions:7,reach_limited:false},new Date('2026-12-24T01:00:00Z'));
  const {table}=promote(fib.spec.store,host(),output,{cite:uncited,protocol,now:new Date('2026-12-25T00:00:00Z')});
  assert.deepEqual(table.rows.map(row=>[row.row,row.commit]),[['awfy-towers','c'.repeat(40)],['row','a'.repeat(40)]]);
  assert.deepEqual(table.provenance.commits,['a'.repeat(40),'c'.repeat(40)]);
  assert.equal(table.provenance.points,2);assert.equal(table.provenance.uncommitted,1);
  // A store whose points were all counted at no commit is refused, naming why.
  const alone=tree(t,'uncommitted'),refused=join(alone.root,'record.json');alone.spec.counted_at=dirty.spec.counted_at;
  writeSettle(alone.spec,alone.identity(),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false});
  assert.throws(()=>promote(alone.spec.store,host(),refused,{cite:uncited,protocol}),/holds no settle point counted at a commit: 1 from this driver were counted where the checkout differs/);
  assert.equal(existsSync(refused),false);
});

test('--record keeps every commit its table cites reachable through refs/cited',t=>{
  const root=testScratch(t,'count-settle-cite'),env=testEnvironment();
  const git=(...args:string[])=>{const result=spawnSync('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);return result.stdout.trim();};
  git('init','-q');git('config','user.name','Cite control');git('config','user.email','control@example.invalid');
  git('commit','--allow-empty','-qm','measured');const measured=git('rev-parse','HEAD');
  git('commit','--allow-empty','-qm','later');git('update-ref','-d','refs/heads/'+git('branch','--show-current'));
  assert.deepEqual(citeCommits(root,[measured,measured],env),[measured]);
  assert.equal(git('rev-parse','refs/cited/'+measured),measured);
  assert.deepEqual(citeCommits(root,[measured],env),[measured],'an existing pointer at the commit is kept');
  assert.throws(()=>citeCommits(root,['f'.repeat(40)],env),/cites f{40}, which this repository does not hold/);
});

test('--record promotes a reused store\'s points at the current driver and leaves an earlier driver\'s',t=>{
  // A build directory's store outlives a count-driver.ts edit: the earlier
  // driver's point of the same cell stays beside the current one.
  const cell=tree(t,'reused'),output=join(cell.root,'record.json'),earlier=Buffer.from('the earlier count driver\n');
  writeSettle(cell.spec,cell.identity(earlier),{warmup:900,reps:90,per_operation_instructions:9,reach_limited:true},new Date('2026-12-24T00:00:00Z'));
  writeSettle(cell.spec,cell.identity(),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false},new Date('2026-12-23T00:00:00Z'));
  const {table}=promote(cell.spec.store,host(),output,{cite:uncited,protocol,now:new Date('2026-12-25T00:00:00Z')});
  assert.deepEqual(table.rows.map(row=>[row.row,row.warmup,row.identity]),[['row',100,cell.identity().identity]],'the newer point is the earlier driver\'s, and is left');
  assert.equal(table.provenance.points,1);assert.equal(table.provenance.other_drivers,1);
});

test('--record refuses a point whose row, column or file name is not its identity\'s',t=>{
  // fib's node point, its outer row changed to another row's: promoted, it
  // would replace that row's entry with fib's identity.
  const cell=tree(t,'malformed'),output=join(cell.root,'record.json'),{identity}=cell.identity();
  writeSettle(cell.spec,cell.identity(),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false});
  const stored=join(cell.spec.store,identity+'.json'),point=JSON.parse(readFileSync(stored,'utf8'));
  const record=()=>promote(cell.spec.store,host(),output,{cite:uncited,protocol});
  writeFileSync(stored,JSON.stringify({...point,row:'awfy-deltablue'}));
  assert.throws(record,/names awfy-deltablue node, and its identity row node/);
  writeFileSync(stored,JSON.stringify({...point,column:'Bun JIT'}));
  assert.throws(record,/names row Bun JIT, and its identity row node/);
  assert.throws(()=>recordedSettle(cell.spec,identity,join(cell.root,'none.json')),/names row Bun JIT, and its identity row node/,'a count refuses it too');
  writeFileSync(stored,JSON.stringify(point));
  renameSync(stored,join(cell.spec.store,'e'.repeat(64)+'.json'));
  assert.throws(record,/holds the point of another identity/);
});

test('a spec is validated whole before any count uses it',()=>{
  const spec={store:'/s',row:'r',column:'Java',files:{classes:'/c'},paths:{root:'/r'},counted_at:{commit:'a'.repeat(40)}};
  assert.deepEqual(parseSettleSpec(JSON.stringify(spec)),spec);
  const unsourced={...spec,counted_at:{commit:null,why:'the checkout differs'}};
  assert.deepEqual(parseSettleSpec(JSON.stringify(unsourced)),unsourced);
  assert.throws(()=>parseSettleSpec(JSON.stringify({...spec,counted_at:undefined})),/spec counted_at is not an object/);
  assert.throws(()=>parseSettleSpec(JSON.stringify({...spec,counted_at:{commit:'HEAD'}})),/spec counted_at commit is not a full commit SHA/);
  assert.throws(()=>parseSettleSpec(JSON.stringify({...spec,counted_at:{commit:null}})),/spec counted_at reason is not a name/);
  assert.throws(()=>parseSettleSpec(JSON.stringify({...spec,store:'relative'})),/spec store is not an absolute path/);
  assert.throws(()=>parseSettleSpec(JSON.stringify({...spec,paths:{classes:'/d'}})),/names classes twice/);
  assert.throws(()=>parseSettleSpec(JSON.stringify({...spec,files:{classes:3}})),/spec files classes is not an absolute path/);
});

test('a version 1 store, which predates counted_at, is refused by name by a count and by --record',t=>{
  const cell=tree(t,'version-1'),output=join(cell.root,'record.json'),{identity}=cell.identity();
  writeSettle(cell.spec,cell.identity(),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false});
  const stored=join(cell.spec.store,identity+'.json'),point=JSON.parse(readFileSync(stored,'utf8'));
  assert.equal(point.version,2);
  const {counted_at:_,...earlier}={...point,version:1};
  writeFileSync(stored,JSON.stringify(earlier));
  const named=/count-settle store version 1 predates counted_at; re-settle or migrate/;
  assert.throws(()=>recordedSettle(cell.spec,identity,join(cell.root,'none.json')),named);
  assert.throws(()=>promote(cell.spec.store,host(),output,{cite:uncited,protocol}),named);
  assert.equal(existsSync(output),false);
});

test('a row is replaced only by a point measured later, in whichever order stores are promoted',t=>{
  // awfy-towers' Java point, settled twice: a store counted later holds the
  // newer measurement, and promoting the earlier store after it leaves it.
  const newer=tree(t,'order-newer'),earlier=tree(t,'order-earlier');
  earlier.spec.store=join(earlier.root,'earlier-store');
  writeSettle(newer.spec,newer.identity(),{warmup:1699,reps:170,per_operation_instructions:5,reach_limited:false},new Date('2026-12-24T20:37:36Z'));
  writeSettle(earlier.spec,earlier.identity(),{warmup:1831,reps:184,per_operation_instructions:5,reach_limited:false},new Date('2026-12-24T18:30:11Z'));
  const newest=[['row','node',1699,170,'2026-12-24T20:37:36.000Z']];
  const rows=(table:{rows:{row:string;column:string;warmup:number;reps:number;measured_at:string}[]})=>table.rows.map(row=>[row.row,row.column,row.warmup,row.reps,row.measured_at]);
  for(const order of [[newer,earlier],[earlier,newer]]){
    const output=join(newer.root,`order-${order[0]===newer?'newer-first':'earlier-first'}.json`);
    const first=promote(order[0]!.spec.store,host(),output,{cite:uncited,protocol});
    const second=promote(order[1]!.spec.store,host(),output,{cite:uncited,protocol});
    assert.deepEqual(rows(second.table),newest);assert.deepEqual(rows(readSettleTable(output)!),newest);
    if(order[0]===newer){
      assert.deepEqual(second.older,[{row:'row',column:'node',incoming:'2026-12-24T18:30:11.000Z',kept:'2026-12-24T20:37:36.000Z'}]);
      assert.equal(second.changed,false,'an older point applies nothing and rewrites nothing');
    }else{assert.deepEqual(first.older,[]);assert.deepEqual(second.older,[]);assert.equal(second.table.provenance.promoted,1);}
  }
  // The same point promoted again changes nothing and names nothing.
  const output=join(newer.root,'again.json');
  promote(newer.spec.store,host(),output,{cite:uncited,protocol});
  assert.deepEqual(promote(newer.spec.store,host(),output,{cite:uncited,protocol}).older,[]);
});

test('--check reproduces a table from the store it cites, byte for byte, and names a changed store or a merged table',t=>{
  const cell=tree(t,'check'),other=tree(t,'check-other'),output=join(cell.root,'record.json');
  writeSettle(cell.spec,cell.identity(),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false},new Date('2026-12-23T00:00:00Z'));
  const {table}=promote(cell.spec.store,host(),output,{cite:uncited,protocol,now:new Date('2026-12-25T00:00:00Z')});
  assert.equal(table.provenance.store,cell.spec.store);assert.match(String(table.provenance.store_sha256),/^[a-f0-9]{64}$/);
  checkTable(cell.spec.store,output,protocol);
  // Another store's newer row merged in: no single store reproduces the table.
  other.spec.row='other';
  writeSettle(other.spec,other.identity(),{warmup:300,reps:30,per_operation_instructions:7,reach_limited:false},new Date('2026-12-24T00:00:00Z'));
  promote(other.spec.store,host(),output,{cite:uncited,protocol,now:new Date('2026-12-26T00:00:00Z')});
  assert.throws(()=>checkTable(other.spec.store,output,protocol),/does not reproduce .*kept rows or provenance the store alone does not make/);
  // A store that gained a point since the table was recorded is not its store.
  promote(other.spec.store,host(),join(other.root,'alone.json'),{cite:uncited,protocol,now:new Date('2026-12-26T00:00:00Z')});
  checkTable(other.spec.store,join(other.root,'alone.json'),protocol);
  const late=tree(t,'check-late');late.spec.row='late';late.spec.store=other.spec.store;
  writeSettle(late.spec,late.identity(),{warmup:400,reps:40,per_operation_instructions:8,reach_limited:false});
  assert.throws(()=>checkTable(other.spec.store,join(other.root,'alone.json'),protocol),/is not the store .* cites: its digest is/);
});

/** The command, from a staged closure in its own repository, whose commits it cites. */
function command(t:Parameters<typeof testScratch>[0]){
  const root=testScratch(t,'count-settle-cli'),env=testEnvironment();
  const packet=JSON.parse(readFileSync(env.NTS_HOST_OBSERVATIONS!,'utf8'));
  writeFileSync(env.NTS_HOST_OBSERVATIONS!,JSON.stringify({...packet,cpuModel:'Test CPU @ 1.00GHz'}));
  copyModuleClosure(['tooling/bench/count-settle.ts'],root);
  const git=(...args:string[])=>{const result=spawnSync('git',gitArguments(args),{cwd:root,env,encoding:'utf8'});assert.equal(result.status,0,result.stderr);return result.stdout.trim();};
  git('init','-q');git('add','-A');git('commit','-qm','closure');
  const script=join(root,'tooling/bench/count-settle.ts'),args=(store:string,output:string)=>[script,'--record','--from',store,'--out',output];
  return {root,env,git,head:git('rev-parse','HEAD'),args,
    record:(store:string,output:string)=>spawnSync(process.execPath,args(store,output),{cwd:root,env,encoding:'utf8'})};
}

test('--record cites every commit before it publishes: a refused citation leaves the previous table byte for byte',t=>{
  const {root,git,head,record:run}=command(t);
  const before=tree(t,'cli-before'),output=join(before.root,'table.json');
  writeSettle(before.spec,before.identity(),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false},new Date('2026-12-23T00:00:00Z'));
  promote(before.spec.store,host(),output,{cite:uncited,protocol});
  const previous=readFileSync(output,'utf8');
  const record=(store:string)=>run(store,output);
  const newer=(name:string,commit:string)=>{
    const cell=tree(t,name);cell.spec.counted_at={commit};
    writeSettle(cell.spec,cell.identity(),{warmup:200,reps:20,per_operation_instructions:6,reach_limited:false},new Date('2026-12-26T00:00:00Z'));
    return cell.spec.store;
  };
  const missing=record(newer('cli-missing','f'.repeat(40)));
  assert.notEqual(missing.status,0);assert.match(missing.stderr,/the table cites f{40}, which this repository does not hold/);
  assert.equal(readFileSync(output,'utf8'),previous,'a commit missing from the object store publishes nothing');
  const store=newer('cli-blocked',head);
  writeFileSync(join(root,'.git/refs/cited'),'a file where the cited refs belong\n');
  const blocked=record(store);
  assert.notEqual(blocked.status,0);assert.match(blocked.stderr,new RegExp(`refs/cited/${head} cannot be made`));
  assert.equal(readFileSync(output,'utf8'),previous,'a failed ref write publishes nothing');
  rmSync(join(root,'.git/refs/cited'));
  const made=record(store);
  assert.equal(made.status,0,made.stderr);assert.match(made.stdout,new RegExp(`cited ${head}`));
  assert.equal(git('rev-parse','refs/cited/'+head),head);
  assert.deepEqual(readSettleTable(output)!.rows.map(row=>[row.warmup,row.commit]),[[200,head]]);
});

/**
 * awfy-towers' Java point as the retained JDK 27 controls settled it twice:
 * one identity, an earlier and a later measurement, each in its own store.
 */
const EARLIER={warmup:1877,reps:171,measured_at:'2026-12-25T00:04:28.332Z'},LATER={warmup:1828,reps:183,measured_at:'2026-12-25T00:13:20.653Z'};
function towers(t:Parameters<typeof testScratch>[0],name:string,point:typeof EARLIER,commit='a'.repeat(40)){
  const cell=tree(t,name);cell.spec.row='awfy-towers';cell.spec.column='Java';cell.spec.counted_at={commit};
  writeSettle(cell.spec,cell.identity(),{warmup:point.warmup,reps:point.reps,per_operation_instructions:5,reach_limited:false},new Date(point.measured_at));
  return {...cell,stored:join(cell.spec.store,cell.identity().identity+'.json')};
}
const towersRow=(output:string)=>readSettleTable(output)!.rows.map(row=>[row.row,row.column,row.warmup,row.reps,row.measured_at]);
/**
 * Reads a pipe until its text matches or every writer has closed it: a wait
 * on the writer's own output, which ends when the writer exits.
 */
function readUntil(fd:number,pattern:RegExp):string{
  let text='';const chunk=Buffer.alloc(4096);
  for(let read=1;!pattern.test(text)&&read>0;text+=chunk.toString('utf8',0,read))read=readSync(fd,chunk,0,chunk.length,null);
  return text;
}

test('two --record commands on one table take it in turn: whichever runs during the other\'s citations, the newer point stays',async t=>{
  // The second command starts while the first, in process, is citing: it
  // must wait for the first's table and promote onto it, not onto the table
  // both read before either published.
  const cli=command(t);
  const earlier=towers(t,'race-earlier',EARLIER,cli.head),later=towers(t,'race-later',LATER,cli.head);
  for(const [first,second] of [[earlier,later],[later,earlier]] as const){
    const folder=join(first.root,'race'),output=join(folder,'table.json'),fifo=join(folder,'second.err'),out=join(folder,'second.out');
    mkdirSync(folder,{recursive:true});
    const made=spawnSync('mkfifo',[fifo],{encoding:'utf8'});assert.equal(made.status,0,made.stderr);
    let child:ChildProcess|undefined,errors=-1,said='';
    promote(first.spec.store,host(),output,{cite:()=>{
      // The second command's stderr is a pipe this test reads, blocking: a
      // reader opened without waiting lets the writer's end open, and the
      // blocking reader opens while that writer is held.
      const pending=openSync(fifo,constants.O_RDONLY|constants.O_NONBLOCK),writer=openSync(fifo,'w'),stdout=openSync(out,'w');
      child=spawn(process.execPath,cli.args(second.spec.store,output),{cwd:cli.root,env:cli.env,stdio:['ignore',stdout,writer]});
      errors=openSync(fifo,'r');closeSync(writer);closeSync(stdout);closeSync(pending);
      // The barrier: the second command says it waits for this one's table.
      said=readUntil(errors,/waiting up to \d+ s/);
      assert.match(said,/another --record is writing into .*; waiting up to \d+ s for it/,'the second --record waits for the first');
      assert.equal(existsSync(output),false,'nothing is published before the citations');
    },protocol,waiting:message=>assert.fail('the first --record waited: '+message)});
    const status=await new Promise<number|null>(done=>child!.once('close',done));
    said+=readUntil(errors,/(?!)/);closeSync(errors);
    assert.equal(status,0,said);
    assert.deepEqual(towersRow(output),[['awfy-towers','Java',LATER.warmup,LATER.reps,LATER.measured_at]],`${first===earlier?'earlier':'later'} first`);
    if(second===earlier)assert.match(readFileSync(out,'utf8'),
      new RegExp(`kept awfy-towers Java, measured ${LATER.measured_at}; the store's point from ${EARLIER.measured_at} is older[^]*is unchanged`));
  }
});

test('a promotion reads its store once: a point refreshed meanwhile cannot lend the table its digest',t=>{
  // A count refreshes awfy-towers Java's point in the store after --record
  // has read it: the table holds the rows it chose and the digest of those
  // bytes, never the refreshed store's.
  const cell=towers(t,'one-read',EARLIER),later=towers(t,'one-read-later',LATER),output=join(cell.root,'record.json');
  const earlierBytes=readFileSync(cell.stored),snapshot=readStore(cell.spec.store);
  writeFileSync(cell.stored,readFileSync(later.stored));
  const {table}=promotion(snapshot,host(),undefined,protocol);
  durableRecord(output,table);
  assert.deepEqual(towersRow(output),[['awfy-towers','Java',EARLIER.warmup,EARLIER.reps,EARLIER.measured_at]]);
  assert.equal(table.provenance.store_sha256,snapshot.sha256,'the digest of the bytes its rows came from');
  assert.notEqual(readStore(cell.spec.store).sha256,snapshot.sha256);
  assert.throws(()=>checkTable(cell.spec.store,output,protocol),/is not the store .* cites: its digest is/);
  writeFileSync(cell.stored,earlierBytes);
  checkTable(cell.spec.store,output,protocol);
  // promote reads the store once, the same way.
  const promoted=join(cell.root,'promoted.json');
  promote(cell.spec.store,host(),promoted,{cite:()=>writeFileSync(cell.stored,readFileSync(later.stored)),protocol,now:new Date(String(table.provenance.recorded_at))});
  assert.equal(readSettleTable(promoted)!.provenance.store_sha256,snapshot.sha256);
});

test('a measured_at that is not a canonical UTC instant is refused by name, with its file and row, and the valid newer point still wins',t=>{
  const newer=towers(t,'instant-newer',LATER),earlier=towers(t,'instant-earlier',EARLIER),output=join(newer.root,'record.json');
  promote(newer.spec.store,host(),output,{cite:uncited,protocol});
  const before=readFileSync(output,'utf8'),point=JSON.parse(readFileSync(earlier.stored,'utf8'));
  const escaped=(text:string)=>text.replace(/[.*+?^${}()|[\]\\]/g,'\\$&');
  for(const malformed of ['tomorrow','2026-12-26','2026-12-26T00:04:28.332+02:00','2026-02-30T00:04:28.332Z']){
    writeFileSync(earlier.stored,JSON.stringify({...point,measured_at:malformed}));
    const named=new RegExp(escaped(`${earlier.stored} (awfy-towers Java) measured_at ${JSON.stringify(malformed)} is not a canonical UTC instant`));
    assert.throws(()=>promote(earlier.spec.store,host(),output,{cite:uncited,protocol}),named);
    assert.equal(readFileSync(output,'utf8'),before,malformed+' writes nothing');
    const alone=join(earlier.root,'alone.json');
    assert.throws(()=>promote(earlier.spec.store,host(),alone,{cite:uncited,protocol}),named);
    assert.equal(existsSync(alone),false,malformed+' alone writes nothing');
    assert.throws(()=>recordedSettle(earlier.spec,point.identity,join(earlier.root,'none.json')),named,'a count refuses it too');
  }
  assert.deepEqual(towersRow(output),[['awfy-towers','Java',LATER.warmup,LATER.reps,LATER.measured_at]]);
  // The committed table's rows are held to the same form.
  const table=JSON.parse(before);table.rows[0].measured_at='tomorrow';writeFileSync(output,JSON.stringify(table));
  assert.throws(()=>readSettleTable(output),new RegExp(escaped(`${output} row 0 (awfy-towers Java) measured_at "tomorrow" is not a canonical UTC instant`)));
});

test('a row kept from the previous table is the bytes it was, and recording one store again leaves the table byte for byte',t=>{
  const cell=tree(t,'stable'),other=tree(t,'stable-other'),output=join(cell.root,'record.json');
  other.spec.row='other';
  writeSettle(cell.spec,cell.identity(),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false},new Date('2026-12-23T00:00:00Z'));
  writeSettle(other.spec,other.identity(),{warmup:300,reps:30,per_operation_instructions:7,reach_limited:false},new Date('2026-12-24T00:00:00Z'));
  promote(cell.spec.store,host(),output,{cite:uncited,protocol,now:new Date('2026-12-25T00:00:00Z')});
  const first=readFileSync(output,'utf8');
  const again=promote(cell.spec.store,host(),output,{cite:()=>assert.fail('nothing to cite'),protocol,now:new Date('2026-12-26T00:00:00Z')});
  assert.equal(again.changed,false);assert.equal(readFileSync(output,'utf8'),first,'the same store again rewrites nothing');
  checkTable(cell.spec.store,output,protocol);
  promote(other.spec.store,host(),output,{cite:uncited,protocol,now:new Date('2026-12-27T00:00:00Z')});
  const kept=(text:string)=>JSON.stringify(JSON.parse(text).rows.find((row:{row:string})=>row.row==='row'));
  assert.equal(kept(readFileSync(output,'utf8')),kept(first),'the kept row is serialized as it was');
});
