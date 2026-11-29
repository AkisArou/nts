import {testEnvironment} from "./test-environment.ts";
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {writeFileSync,readFileSync,rmSync,chmodSync,mkdirSync,existsSync,readdirSync,statSync} from 'node:fs';
import {join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {spawnSync} from 'node:child_process';
import {newTestScratch} from './test-scratch.ts';

const helper=fileURLToPath(new URL('./corpus.ts',import.meta.url));
function fixture(body:(root:string,suite:string)=>void){
  const root=newTestScratch('corpus-gate');
  const suite=join(root,'suite.cjs');
  writeFileSync(suite,[
    "#!/usr/bin/env node",
    "const fs=require('node:fs');",
    "fs.writeFileSync(process.env.MOCK_TRACE,JSON.stringify(process.argv.slice(2)));",
    "if(process.env.MOCK_STOP)fs.writeFileSync(process.argv[process.argv.indexOf('--rows')+1],JSON.stringify({examined:{outcome:process.env.MOCK_WRONG?{Failed:'known failure'}:'Lowered',uncompilable:false,unverifiable:false,incomplete:[{kind:process.env.MOCK_STOP,reason:'verifier incomplete',case_index:null}]}})+'\\n');",
    "if(process.env.MOCK_EXIT==='1'){console.log('suite failed deliberately');process.exit(1)}",
    "fs.writeFileSync(process.argv[process.argv.indexOf('--report')+1],'# mock page\\n');",
    "console.log((process.env.MOCK_CASES??'1')+' single-file cases');",
    "console.log('  frontend failed '+(process.env.MOCK_FRONTEND_FAILURES??'0'));",
    "console.log('  invalid HIR 0');",
    "console.log('  compiler crashed '+(process.env.MOCK_CRASHES??'0'));",
    "console.log('  uncompilable C 0');",
    "console.log('  unverifiable class 0');",
  ].join(String.fromCharCode(10)));chmodSync(suite,0o755);
  try{body(root,suite)}finally{rmSync(root,{recursive:true,force:true})}
}
const outOf=(root:string)=>join(root,'run','corpus');
function run(root:string,suite:string,mode:string,extra:Record<string,string>={},out:readonly string[]=['--out',outOf(root)]){
  return spawnSync(process.execPath,[helper,root,mode,...out],{encoding:'utf8',env:{...testEnvironment(),NTS_SUITE_BIN:suite,MOCK_TRACE:join(root,'trace'),...extra}});
}

test('the gate selects the stable population and writes only into its named directory',()=>fixture((root,suite)=>{
  const out=outOf(root);
  const result=run(root,suite,'core');assert.equal(result.status,0,result.stderr+result.stdout);
  const args=JSON.parse(readFileSync(join(root,'trace'),'utf8'));
  assert.deepEqual(args,['--root',root,'--rows',join(out,'rows.jsonl'),'--report',join(out,'corpus.md')]);
  assert.match(readFileSync(join(out,'suite-report.txt'),'utf8'),/invalid HIR 0/);
  assert.equal(readFileSync(join(out,'corpus.md'),'utf8'),'# mock page\n');
  assert.match(result.stdout,new RegExp(`page: ${join(out,'corpus.md')}`));
  // Nothing beside the suite's own trace and the named directory: no target/, no results/.
  assert.deepEqual(readdirSync(root).sort(),['run','suite.cjs','trace']);
}));
test('the tracked page of the tree under check is left byte for byte as it was',()=>fixture((root,suite)=>{
  const tracked=join(root,'results','suite','corpus.md');
  mkdirSync(join(root,'results','suite'),{recursive:true});writeFileSync(tracked,'# committed page\n');
  const before=statSync(tracked,{bigint:true});
  const result=run(root,suite,'core');assert.equal(result.status,0,result.stderr+result.stdout);
  const after=statSync(tracked,{bigint:true});
  assert.equal(readFileSync(tracked,'utf8'),'# committed page\n');
  assert.equal(after.mtimeNs,before.mtimeNs);assert.equal(after.ino,before.ino);
  assert.deepEqual(readdirSync(join(root,'results','suite')),['corpus.md']);
  assert.ok(existsSync(join(outOf(root),'corpus.md')));
}));
test('a run without a named output directory refuses before the suite starts',()=>fixture((root,suite)=>{
  for(const out of [[],['--out'],['--report',join(root,'x')],['--out',outOf(root),'extra']]){
    const result=run(root,suite,'core',{},out);assert.equal(result.status,2,JSON.stringify(out));
    assert.match(result.stderr,/usage: corpus\.ts root core --out dir/);
    assert.ok(!existsSync(join(root,'trace')),'the suite never ran');
  }
}));
test('frontend failures cannot pass because HIR remains zero',()=>fixture((root,suite)=>{
  for(const mode of ['core']){
    const result=run(root,suite,mode,{MOCK_FRONTEND_FAILURES:'1'});assert.equal(result.status,1);assert.match(result.stdout,/frontend failures must be zero/);
  }
}));
test('an aborted suite fails explicitly in either mode',()=>fixture((root,suite)=>{
  for(const mode of ['core']){
    const result=run(root,suite,mode,{MOCK_EXIT:'1'});assert.equal(result.status,1);assert.match(result.stdout,/suite failed deliberately/);assert.match(result.stdout,/TypeScript corpus did not finish/);
  }
}));

test('an empty population is unmeasured in either mode',()=>fixture((root,suite)=>{
  for(const mode of ['core']){
    const result=run(root,suite,mode,{MOCK_CASES:'0'});assert.equal(result.status,1);assert.match(result.stdout,/measured no cases/);
  }
}));

test('a completed population with a compiler crash fails',()=>fixture((root,suite)=>{
  const result=run(root,suite,'core',{MOCK_CRASHES:'1'});
  assert.equal(result.status,1);assert.match(result.stdout,/compiler crashes must be zero/);
}));

test('the full survey is not a landing or wide-step selector',()=>fixture((root,suite)=>{
  const result=run(root,suite,'full');assert.equal(result.status,2);
}));

test('a verifier stop holds unless a completed corpus failure already exists',()=>fixture((root,suite)=>{
  const resultPath=join(root,'step.json');
  for(const kind of ['hung','runaway']) {
    const env={MOCK_STOP:kind,NTS_GATE_STEP:'corpus',NTS_GATE_STEP_ATTEMPT:'verifier-control',NTS_GATE_STEP_RESULT:resultPath};
    const held=run(root,suite,'core',env);assert.equal(held.status,124,held.stdout+held.stderr);
    assert.equal(JSON.parse(readFileSync(resultPath,'utf8')).verdict,'NOT RUN');
    const failed=run(root,suite,'core',{...env,MOCK_WRONG:'1'});assert.equal(failed.status,1,failed.stdout+failed.stderr);
    const frame=JSON.parse(readFileSync(resultPath,'utf8'));assert.equal(frame.kind,kind);assert.equal(frame.verdict,'FAIL');assert.equal(frame.completedFailures,1);
  }
}));
