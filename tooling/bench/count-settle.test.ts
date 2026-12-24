import assert from 'node:assert/strict';
import test from 'node:test';
import {chmodSync,mkdirSync,readFileSync,renameSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {testScratch} from '../gate/test-scratch.ts';
import {parseSettleSpec,promote,readSettleTable,recordedSettle,SETTLE_PROTOCOL,settleIdentity,writeSettle,type SettleSpec} from './count-settle.ts';

const protocol=readFileSync(SETTLE_PROTOCOL);
/**
 * A row's counted process as two trees would build it: an engine, and a
 * workspace whose generated entry names its own absolute path, as
 * host-columns.ts's entry imports its timer.
 */
const host=(model='Test CPU @ 1.00GHz')=>({cpuModel:()=>model});
function tree(t:Parameters<typeof testScratch>[0],name:string,engine='engine 1.0\n',source='export const work = 1;\n'){
  const root=testScratch(t,'count-settle-'+name),out=join(root,'target/bench'),workspace=join(out,'row.workspace');
  mkdirSync(join(workspace,'src'),{recursive:true});
  writeFileSync(join(workspace,'entry.ts'),`import {measure} from ${JSON.stringify(join(workspace,'timer.ts'))};\n`);
  writeFileSync(join(workspace,'timer.ts'),'export function measure() {}\n');
  writeFileSync(join(workspace,'src/case.ts'),source);
  const program=join(root,'engine');writeFileSync(program,engine);chmodSync(program,0o755);
  const spec:SettleSpec={store:join(out,'count-settle'),row:'row',column:'node',files:{workspace},paths:{root,out}};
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
  const cell=tree(t,'promote'),other=tree(t,'promote-other'),output=join(cell.root,'record.json'),commit='a'.repeat(40);
  other.spec.row='other';other.spec.store=cell.spec.store;
  writeSettle(cell.spec,cell.identity(),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false},new Date('2026-12-23T00:00:00Z'));
  writeSettle(other.spec,other.identity(),{warmup:300,reps:30,per_operation_instructions:7,reach_limited:false},new Date('2026-12-23T00:00:00Z'));
  const record=(store:string,sha:string,driver=protocol)=>promote(store,sha,host(),output,driver,new Date('2026-12-25T00:00:00Z'));
  const first=record(cell.spec.store,commit);
  assert.deepEqual(first.rows.map(row=>[row.row,row.warmup]),[['other',300],['row',100]]);
  // A newer point for one cell, under a changed engine, replaces only its row.
  const changed=tree(t,'promote-engine','engine 2\n');changed.spec.store=join(cell.root,'second-store');
  writeSettle(changed.spec,changed.identity(),{warmup:150,reps:10,per_operation_instructions:4,reach_limited:false},new Date('2026-12-24T00:00:00Z'));
  const second=record(changed.spec.store,'b'.repeat(40));
  assert.deepEqual(second.rows.map(row=>[row.row,row.warmup,row.commit[0]]),[['other',300,'a'],['row',150,'b']]);
  assert.deepEqual(readSettleTable(output),second);
  assert.equal(second.provenance.tool,'tooling/bench/count-settle.ts --record');assert.equal(second.provenance.cpu_model,'Test CPU @ 1.00GHz');
  assert.throws(()=>record(cell.spec.store,commit,Buffer.from('another driver')),/holds no settle point from this count driver \([a-f0-9]{64}\): its 2 are from another/);
  assert.throws(()=>record(cell.spec.store,'HEAD'),/not a full SHA/);
});

test('--record promotes a reused store\'s points at the current driver and leaves an earlier driver\'s',t=>{
  // A build directory's store outlives a count-driver.ts edit: the earlier
  // driver's point of the same cell stays beside the current one.
  const cell=tree(t,'reused'),output=join(cell.root,'record.json'),earlier=Buffer.from('the earlier count driver\n');
  writeSettle(cell.spec,cell.identity(earlier),{warmup:900,reps:90,per_operation_instructions:9,reach_limited:true},new Date('2026-12-24T00:00:00Z'));
  writeSettle(cell.spec,cell.identity(),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false},new Date('2026-12-23T00:00:00Z'));
  const table=promote(cell.spec.store,'c'.repeat(40),host(),output,protocol,new Date('2026-12-25T00:00:00Z'));
  assert.deepEqual(table.rows.map(row=>[row.row,row.warmup,row.identity]),[['row',100,cell.identity().identity]],'the newer point is the earlier driver\'s, and is left');
  assert.equal(table.provenance.points,1);assert.equal(table.provenance.other_drivers,1);
});

test('--record refuses a point whose row, column or file name is not its identity\'s',t=>{
  // fib's node point, its outer row changed to another row's: promoted, it
  // would replace that row's entry with fib's identity.
  const cell=tree(t,'malformed'),output=join(cell.root,'record.json'),{identity}=cell.identity();
  writeSettle(cell.spec,cell.identity(),{warmup:100,reps:10,per_operation_instructions:5,reach_limited:false});
  const stored=join(cell.spec.store,identity+'.json'),point=JSON.parse(readFileSync(stored,'utf8'));
  const record=()=>promote(cell.spec.store,'d'.repeat(40),host(),output,protocol);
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
  const spec={store:'/s',row:'r',column:'Java',files:{classes:'/c'},paths:{root:'/r'}};
  assert.deepEqual(parseSettleSpec(JSON.stringify(spec)),spec);
  assert.throws(()=>parseSettleSpec(JSON.stringify({...spec,store:'relative'})),/spec store is not an absolute path/);
  assert.throws(()=>parseSettleSpec(JSON.stringify({...spec,paths:{classes:'/d'}})),/names classes twice/);
  assert.throws(()=>parseSettleSpec(JSON.stringify({...spec,files:{classes:3}})),/spec files classes is not an absolute path/);
});
