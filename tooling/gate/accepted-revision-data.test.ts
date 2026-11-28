import assert from 'node:assert/strict';
import {beforeEach,test} from 'node:test';
import {acceptedRevisionData,acceptedRevision,type AcceptedRevision} from './accepted-revision-data.ts';
import {gateSteps,owed,TREE_CHECKS} from './owed.mjs';
import {selectorFixture} from './selector-observations-fixture.ts';
import {forbidLiveCalls} from './pure-test-fixture.ts';

beforeEach(t=>forbidLiveCalls(t));

const plan=acceptedRevisionData(new URL('../../docs/plan.md',import.meta.url));
const records=acceptedRevisionData(new URL('../../docs/records/',import.meta.url));
const main='a'.repeat(40),candidate='b'.repeat(40);

function revisionFixture(blobs:Record<string,string>){
  const refs={main,head:main},dirty=new Map<string,string>();
  const revisions=new Map([[main,new Map(Object.entries(blobs))]]);
  const result=(stdout:string,status=0,stderr='')=>({stdout,status,stderr});
  const git=(args:string[])=>{
    const [command,operand]=args;
    if(command==='rev-parse'){
      assert.deepEqual(args,['rev-parse','--verify','refs/heads/main^{commit}']);
      return refs.main?result(refs.main+'\n'):result('',128,'accepted ref is gone');
    }
    if(command==='show'){
      const [sha,path]=operand!.split(':');
      const value=revisions.get(sha!)?.get(path!);
      return value===undefined?result('',128,'blob is missing'):result(value);
    }
    assert.equal(command,'grep','unexpected Git command');
    const [pattern,sha,separator,prefix]=args.slice(-4);
    assert.equal(separator,'--');
    const tree=revisions.get(sha!);
    assert.ok(tree,'grep must use a captured commit');
    let regex:RegExp;
    try{regex=new RegExp(pattern!,'g');}catch{return result('',128,'invalid grep pattern');}
    const rows:string[]=[];
    for(const [path,bytes] of tree){
      if(!path.startsWith(prefix!))continue;
      for(const [index,line] of bytes.split('\n').entries()){
        const matches=[...line.matchAll(regex)];
        if(!matches.length)continue;
        if(args.includes('-l')){rows.push(sha+':'+path+'\0');break;}
        if(args.includes('-o')){
          for(const match of matches)rows.push(sha+':'+path+'\0'+(index+1)+'\0'+match[0]+'\n');
        }else rows.push(line+'\n');
      }
    }
    return result(rows.join(''),rows.length?0:1);
  };
  return {refs,dirty,open:()=>acceptedRevision('/virtual/repo',git),
    commit(changes:Record<string,string>){
      revisions.set(candidate,new Map(Object.entries({...blobs,...changes})));refs.head=candidate;dirty.clear();
    }};
}

function withReader(reader:ReturnType<typeof acceptedRevision>,observe:(reader:AcceptedRevision)=>void){
  assert.ok(!('error' in reader));
  observe(reader);
}

test('accepted revision show and grep retain main blobs across dirty and committed candidate edits',()=>{
  const s=revisionFixture({'docs/plan.md':'main plan\n','docs/records/receipt.md':'main receipt\n'});
  withReader(s.open(),(reader:AcceptedRevision)=>{
    assert.equal(reader.revision,main);
    assert.equal(reader.show(plan),'main plan\n');assert.equal(reader.grep(records,'absent'),'');
    s.dirty.set('docs/plan.md','dirty plan\n');
    s.dirty.set('docs/records/receipt.md','dirty receipt\n');
    assert.equal(reader.show(plan),'main plan\n');assert.equal(reader.grep(records,'receipt'),'main receipt\n');
    s.commit({'docs/plan.md':'candidate plan\n','docs/records/receipt.md':'candidate receipt\n'});
    assert.equal(reader.show(plan),'main plan\n');assert.equal(reader.grep(records,'receipt'),'main receipt\n');
    withReader(s.open(),(fresh:AcceptedRevision)=>{
      assert.notEqual(s.refs.head,fresh.revision);
      assert.equal(fresh.grep(records,'receipt'),'main receipt\n');
    });
    s.refs.main='';
    assert.equal(reader.show(plan),'main plan\n');
  });
  assert.deepEqual(s.open(),{error:'accepted ref is gone'});
});

test('accepted revision files returns whole matching main blobs by path, never candidate edits',()=>{
  const s=revisionFixture({'docs/records/a.md':'one\nneedle here\nthree\n','docs/records/sub/b.md':'needle\n','docs/records/c.md':'nothing\n'});
  withReader(s.open(),(reader:AcceptedRevision)=>{
    const whole=[{path:'docs/records/a.md',text:'one\nneedle here\nthree\n'},{path:'docs/records/sub/b.md',text:'needle\n'}];
    assert.deepEqual(reader.files(records,'needle'),whole);
    assert.deepEqual(reader.files(records,'absent'),[],'no match is a measured empty set');
    s.dirty.set('docs/records/c.md','needle in a working edit\n');
    assert.deepEqual(reader.files(records,'needle'),whole);
    s.commit({'docs/records/c.md':'needle on a candidate\n'});
    assert.deepEqual(reader.files(records,'needle'),whole);
    assert.ok('error' in reader.files(records,'('),'an invalid pattern is an error, not an empty set');
    assert.equal(reader.within(records,'sub/b.md'),'needle\n');
    for(const escape of ['../plan.md','sub/../../plan.md','/etc/passwd',''])assert.ok(typeof reader.within(records,escape)!=='string',escape);
    assert.deepEqual(reader.matches(records,'needle'),[{path:'docs/records/a.md',line:2,match:'needle'},{path:'docs/records/sub/b.md',line:1,match:'needle'}]);
    assert.deepEqual(reader.matches(records,'absent'),[]);
  });
});

test('accepted main plan and record edits owe only their declared tree checks',()=>{
  for(const path of ['docs/plan.md','docs/records/notebooks/candidate.md'])
    assert.deepEqual(gateSteps(owed([{path,added:true}],undefined,selectorFixture())),TREE_CHECKS,path);
});
