import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {deriveBands,writeBands} from './count-bands.ts';
import {COUNT_INSTRUMENT} from './count-driver.ts';
import {testScratch} from '../gate/test-scratch.ts';

// A run's structured count cells (nts-bench --counts), one operation each.
const cells=(native:number,jit:number)=>({native:{instructions:native,reps:1},JIT:{instructions:jit,reps:1}});
function fixture(){
  const commit='a'.repeat(40),rows=[0,1].map(run=>({run,commit,wall_s:1,load:[0,0,0],cells:run?cells(1000001,1070000):cells(1000000,1000000)}));
  const provenance={version:1,instrument:COUNT_INSTRUMENT,source_commit:commit,binary_sha256:'b'.repeat(64),counter_cpu:0,measurement_lock:false,runs:2,case:'fixture',profile:'fixture',unit:'fixture',host:'fixture',command:['nts-bench','--count','fixture'],columns:[{name:'native'},{name:'JIT'}]};
  return {rows,provenance};
}
test('the owner derives each column from its own samples with a stated integer rounding rule',()=>{
  const {rows,provenance}=fixture(),record=deriveBands(rows,provenance);
  assert.deepEqual(record.columns.map(x=>x.band_basis_points),[1,700]);
  assert.deepEqual(record.columns[1]!.samples,[1000000,1070000]);
  assert.equal(record.provenance.source_commit,provenance.source_commit);
  assert.deepEqual(record.observations,rows.map(({cells:_,commit:__,...row})=>row));
  // A count an operation is rounded as the count table rounds it.
  const rounded=deriveBands([{...rows[0]!,cells:{native:{instructions:2_999_999,reps:2},JIT:{instructions:1_000_001,reps:2}}},rows[1]],provenance);
  assert.deepEqual(rounded.columns.map(x=>x.samples[0]),[1_500_000,500_001]);
});
test('partial, mixed, unsafe or measurement-pair cohorts cannot produce a band',()=>{
  const {rows,provenance}=fixture();
  assert.throws(()=>deriveBands(rows.slice(0,1),provenance),/two complete runs/);
  assert.throws(()=>deriveBands([{...rows[0],cells:{native:{instructions:1,reps:1}}},rows[1]],provenance),/incomplete columns: no JIT cell/);
  assert.throws(()=>deriveBands([{...rows[0],cells:{...cells(1,1),JIT:{absent:'refused'}}},rows[1]],provenance),/incomplete columns: JIT has no count \(refused\)/);
  assert.throws(()=>deriveBands([{...rows[0],commit:'c'.repeat(40)},rows[1]],provenance),/different identity/);
  assert.throws(()=>deriveBands([{...rows[0],cells:cells(Number.MAX_SAFE_INTEGER+1,1)},rows[1]],provenance),/safe integer/);
  assert.throws(()=>deriveBands([{...rows[0],cells:cells(1,1)},{...rows[1],cells:cells(Number.MAX_SAFE_INTEGER,1)}],provenance),/derived band is not a safe integer/);
  assert.throws(()=>deriveBands(rows,{...provenance,counter_cpu:4}),/outside CPUs 4-5/);
  assert.throws(()=>deriveBands(rows,{...provenance,measurement_lock:true}),/without the lock/);
  assert.throws(()=>deriveBands(rows,{...provenance,instrument:'raw-wall-calibrated'}),/unsupported count instrument/);
});
test('publication authenticates its raw cohort and leaves a newer record unchanged',t=>{
  const dir=testScratch(t,'count-bands'),cohort=join(dir,'cohort.json'),origin=join(dir,'origin.json'),out=join(dir,'bands.json');
  const {rows,provenance}=fixture();writeFileSync(cohort,JSON.stringify(rows));
  const metadata={...provenance,raw_cohort_sha256:createHash('sha256').update(readFileSync(cohort)).digest('hex')};
  writeFileSync(origin,JSON.stringify(metadata));writeBands(cohort,origin,out);
  assert.equal(JSON.parse(readFileSync(out,'utf8')).columns[0].band_basis_points,1);
  writeFileSync(cohort,JSON.stringify([...rows,rows[1]]));assert.throws(()=>writeBands(cohort,origin,out),/SHA-256 disagrees/);
  writeFileSync(cohort,JSON.stringify(rows));writeFileSync(out,'{"version":2,"future":true}\n');
  assert.throws(()=>writeBands(cohort,origin,out),/unsupported existing record version 2/);
  assert.equal(readFileSync(out,'utf8'),'{"version":2,"future":true}\n');
});
test('a count the driver marked unsettled is never a band sample, and leaves the record unchanged',t=>{
  // A JIT cell accepted at its reach with its windows apart, beside a
  // settled native cell: no band is derived, and the recorded bands stand.
  const {rows,provenance}=fixture();
  const unsettled={...rows[1]!,cells:{...rows[1]!.cells,JIT:{instructions:1_070_000,reps:1,
    unsettled:{warmup:13_333,reach:13_333,work_1_per_op:1_070_000,work_2_per_op:1_391_000,ratio:1.3,reference:1}}}};
  assert.throws(()=>deriveBands([rows[0],unsettled],provenance),/run 1's JIT count is unsettled at warmup 13333: an unsettled count is never a band sample/);
  const dir=testScratch(t,'count-bands-unsettled'),cohort=join(dir,'cohort.json'),origin=join(dir,'origin.json'),out=join(dir,'bands.json');
  writeFileSync(cohort,JSON.stringify(rows));
  writeFileSync(origin,JSON.stringify({...provenance,raw_cohort_sha256:createHash('sha256').update(readFileSync(cohort)).digest('hex')}));
  writeBands(cohort,origin,out);const recorded=readFileSync(out,'utf8');
  writeFileSync(cohort,JSON.stringify([rows[0],unsettled]));
  writeFileSync(origin,JSON.stringify({...provenance,raw_cohort_sha256:createHash('sha256').update(readFileSync(cohort)).digest('hex')}));
  assert.throws(()=>writeBands(cohort,origin,out),/never a band sample/);
  assert.equal(readFileSync(out,'utf8'),recorded);
  // A reach-limited count is settled: it is a sample.
  const limited={...rows[1]!,cells:{...rows[1]!.cells,JIT:{instructions:1_070_000,reps:1,
    reach_limited:{warmup:12_888,reach:12_888,per_operation_instructions:1_070_000,cap_instructions:400_000_000_000}}}};
  assert.deepEqual(deriveBands([rows[0],limited],provenance).columns[1]!.samples,[1_000_000,1_070_000]);
});
