import assert from 'node:assert/strict';
import {test} from 'node:test';
import {readFileSync} from 'node:fs';
import {fileURLToPath} from 'node:url';
import {fileInput} from '../gate/reader-inputs/main.ts';
import {causeOf,causesTable,detailClass,locate,mechanism,obligationsTable,parseArguments,validateComparison,type Observation} from './memory-comparison.ts';

// The compiler's own wire fixture: one difference of each agreement kind,
// every edge and root kind, and a frame context of a site another context
// places on the heap, checked by `comparison::wire`'s contract test.
const CONTRACT=fileURLToPath(fileInput(new URL('../../compiler/core/tests/memory_comparison_contract.json',import.meta.url)));
const contract=()=>JSON.parse(readFileSync(CONTRACT,'utf8')) as Observation;
const RC={backend:'c',provider:'rc'} as const;

test('the compiler contract validates, and every difference is located with its proofs',()=>{
 const observation=validateComparison(contract(),RC);
 const {configuration,rows,stringStorage}=locate('memory','fixture',RC,observation);
 assert.equal(configuration.status,'compared');
 assert.deepEqual(stringStorage.map(row=>[row.id.function,row.context,row.units]),[['fixture','root',128]]);
 assert.equal(configuration.differences,observation.comparison.contexts-observation.comparison.agreeing);
 assert.deepEqual(rows.map(row=>row.agreement),['conservative','proved','unmapped','proved','proved','conservative']);
 // The proved row's proof and its premises travel with it; the others name none.
 assert.deepEqual(rows[1]!.proofs.map(proof=>proof.id),[0,1,2]);
 assert.deepEqual(rows[0]!.proofs,[]);
});

test('a projection that contradicts itself or the wire is an instrument failure',()=>{
 const broken=(edit:(value:any)=>void)=>{const value=contract();edit(value);return ()=>validateComparison(value,RC);};
 assert.throws(broken(value=>{value.comparison.schema=3;}),/foreign placement comparison version/);
 assert.throws(broken(value=>{value.comparison.string_storage[0].units=129;}),/at most 128/);
 assert.throws(()=>validateComparison(contract(),{backend:'llvm',provider:'rc'}),/preparation/);
 assert.throws(broken(value=>{value.comparison.agreeing=0;}),/every context that does not agree is listed/);
 assert.throws(broken(value=>{value.comparison.differences[0].today[0].home='heap';}),/agreeing context is listed/);
 assert.throws(broken(value=>{value.comparison.differences[1].agreement='conservative';}),/contradicts/);
 assert.throws(broken(value=>{value.comparison.differences[2].today_unknown=null;}),/./);
 assert.throws(broken(value=>{value.comparison.differences[0].witness.root.kind='weird';}),/unknown placement comparison root/);
 assert.throws(broken(value=>{value.comparison.proofs.pop();}),/unpublished proof/);
 assert.throws(broken(value=>{value.comparison.differences[0].extra=1;}),/foreign/);
 assert.throws(broken(value=>{value.comparison.differences[0].home='region';}),/owner/);
 // The placement is the join of the contexts' homes and the agreement judges it.
 assert.throws(broken(value=>{value.comparison.differences[0].placement.home='frame';value.comparison.differences[0].placement.reason=null;}),/heap context makes its site heap/);
 assert.throws(broken(value=>{value.comparison.differences[5].placement.deciding=null;}),/deciding context/);
 assert.throws(broken(value=>{value.comparison.differences[5].agreement='proved';}),/contradicts/);
 assert.throws(broken(value=>{delete value.comparison.differences[5].placement.contexts;}),/foreign/);
});

test('one mechanism is one cause wherever it repeats',()=>{
 assert.equal(mechanism('work:entry/work#whole:%251:%50: producing block bb12 is cyclic (or its CFG is unknown) in work:entry/work#whole:%251; older instance retained','work:entry/work#whole:%251'),'its producing block is cyclic');
 assert.equal(mechanism('root:%3: root/a:%2 is a recursive, reentrant or merged activation; root is reached more than once in one activation of its caller; older instance retained','root/a:%2'),
  'its context is a recursive, reentrant or merged activation; a caller is reached more than once in one activation of its caller');
 assert.equal(mechanism('growth storage, reallocated as its owner grows','root'),'growth storage, reallocated as its owner grows');
 const [conservative,,unmapped]=validateComparison(contract(),RC).comparison.differences;
 assert.equal(causeOf(conservative!),'conservative today=frame home=heap(repeated_instances) repeats=producing block bbN is cyclic');
 assert.equal(causeOf(unmapped!),'unmapped today=call-region home=heap(context_budget) unobserved=no actual compiled call');
 const joined=validateComparison(contract(),RC).comparison.differences[5]!;
 assert.equal(causeOf(joined),'conservative today=frame home=heap(repeated_instances) own=frame');
 const observation=validateComparison(contract(),RC);
 const rows=[...locate('memory','a',RC,observation).rows,...locate('programs','b',{backend:'llvm',provider:'nogc'},observation).rows];
 const table=causesTable(rows).trimEnd().split('\n');
 assert.equal(table[0],'cause\tcontexts\tsites\tprojects\tcorpora\tpreparations\texample');
 const repeated=table.find(line=>line.startsWith('conservative today=frame home=heap(repeated_instances) repeats='))!.split('\t');
 assert.deepEqual(repeated.slice(1,6),['2','2','2','memory=1 programs=1','c/rc=1 llvm/nogc=1']);
});

test('arguments name the output and narrow corpora and projects',()=>{
 assert.deepEqual(parseArguments(['--out','x','--jobs','3','--corpus','memory,benchmarks','objects']),{out:'x',jobs:3,corpora:['memory','benchmarks'],only:['objects']});
 assert.throws(()=>parseArguments([]),/usage/);
 assert.throws(()=>parseArguments(['--out','x','--corpus','refusals']),/unknown corpus/);
});

test('obligations are counted once per context by kind and detail class',()=>{
 assert.equal(detailClass('root:%3: unsealed call outcome: Closure { slot: 2 }'),'unsealed call outcome: Closure');
 assert.equal(detailClass('root:%3: unsealed body outcome: Box#get v@raises'),'unsealed body outcome (raises)');
 assert.equal(detailClass('nts_presence_set at aLiteralWith:entry:%7'),'nts_presence_set');
 assert.equal(detailClass('no activation holds both a:entry and b:entry/c:%4'),'no activation holds both');
 assert.equal(detailClass('work:entry/render:%3:%9'),'');
 assert.equal(detailClass(null),'');
 const observation=validateComparison(contract(),RC);
 const first=observation.comparison.differences[0]!;
 for(const slot of [1,3]){
  first.witness.obligations.push({kind:'missing_outcome',detail:`root:%3: unsealed dispatch body outcome: Closure { slot: ${slot} }`});
 }
 assert.equal(detailClass('root:%3: unsealed dispatch body outcome: Virtual { slot: 9, declared: "Box#read" }'),'unsealed dispatch body outcome: Virtual');
 const table=obligationsTable(locate('memory','a',RC,observation).rows).trimEnd().split('\n');
 assert.equal(table[0],'today\tobligation\tdetail\tcontexts\tprimary\tsites');
 assert.ok(table.includes('frame\trepeated_instances\t\t1\t1\t1'),table.join('\n'));
 assert.ok(table.includes('frame\tstorage_bound_unproved\t\t1\t0\t1'),table.join('\n'));
 assert.deepEqual(table.filter(line=>line.includes('unsealed dispatch body outcome: Closure')),
  ['frame\tmissing_outcome\tunsealed dispatch body outcome: Closure\t1\t0\t1']);
});
