import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {beforeEach,test} from 'node:test';
import {acceptedRevisionData,acceptedRevision,type AcceptedRevision} from './accepted-revision-data.ts';
import {gateSteps,owed,TREE_CHECKS} from './owed.mjs';
import {selectorFixture,stockSelectorFacts} from './selector-observations-fixture.ts';
import {rejectLiveTestEffects} from './reject-live-test-effects.ts';

beforeEach(t=>rejectLiveTestEffects(t));

const plan=acceptedRevisionData(new URL('../../docs/plan.md',import.meta.url));
const records=acceptedRevisionData(new URL('../../docs/records/',import.meta.url));
const tree=acceptedRevisionData(new URL('../..',import.meta.url));
const main='a'.repeat(40),candidate='b'.repeat(40);

function revisionFixture(blobs:Record<string,string>){
  const refs={main,head:main};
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
    if(command==='ls-tree'){
      const [flags,sha,separator,specs]=[args.slice(1,3),args[3]!,args[4],args.slice(5)];
      assert.deepEqual(flags,['-r','--full-tree']);assert.equal(separator,'--');
      const tree=revisions.get(sha);
      assert.ok(tree,'ls-tree must use a captured commit');
      const rows=[...tree].filter(([path])=>specs.some(spec=>path===spec||path.startsWith(spec+'/'))).sort(([a],[b])=>a<b?-1:a>b?1:0)
        .map(([path,bytes])=>`100644 blob ${createHash('sha1').update(bytes).digest('hex')}\t${path}\n`);
      return result(rows.join(''));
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
      // :/ is Git's pathspec for the whole tree.
      if(prefix!==':/'&&!path.startsWith(prefix!))continue;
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
  return {refs,open:()=>acceptedRevision('/virtual/repo',git),
    commit(changes:Record<string,string>){
      revisions.set(candidate,new Map(Object.entries({...blobs,...changes})));refs.head=candidate;
    }};
}

function withReader(reader:ReturnType<typeof acceptedRevision>,observe:(reader:AcceptedRevision)=>void){
  assert.ok(!('error' in reader));
  observe(reader);
}

test('accepted revision show and grep keep using the captured main commit',()=>{
  const s=revisionFixture({'docs/plan.md':'main plan\n','docs/records/receipt.md':'main receipt\n'});
  withReader(s.open(),(reader:AcceptedRevision)=>{
    assert.equal(reader.revision,main);
    assert.equal(reader.show(plan),'main plan\n');assert.equal(reader.grep(records,'absent'),'');
    assert.equal(reader.grep(records,'receipt'),'main receipt\n');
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
    s.commit({'docs/records/c.md':'needle on a candidate\n'});
    assert.deepEqual(reader.files(records,'needle'),whole);
    assert.ok('error' in reader.files(records,'('),'an invalid pattern is an error, not an empty set');
    assert.equal(reader.within(records,'sub/b.md'),'needle\n');
    for(const escape of ['../plan.md','sub/../../plan.md','/etc/passwd',''])assert.ok(typeof reader.within(records,escape)!=='string',escape);
    assert.deepEqual(reader.matches(records,'needle'),[{path:'docs/records/a.md',line:2,match:'needle'},{path:'docs/records/sub/b.md',line:1,match:'needle'}]);
    assert.deepEqual(reader.matches(records,'absent'),[]);
  });
});

test('the repository root declares the whole tree of main, and a read never leaves it',()=>{
  const s=revisionFixture({'docs/records/a.md':'needle\n','tests/x/main.ts':'// needle\n','README.md':'none\n'});
  withReader(s.open(),(reader:AcceptedRevision)=>{
    assert.deepEqual(reader.files(tree,'needle'),[{path:'docs/records/a.md',text:'needle\n'},{path:'tests/x/main.ts',text:'// needle\n'}]);
    s.commit({'README.md':'needle on a candidate\n'});
    const rows=reader.matches(tree,'needle');assert.ok(Array.isArray(rows));
    assert.deepEqual(rows.map(row=>row.path),['docs/records/a.md','tests/x/main.ts']);
    assert.equal(reader.within(tree,'tests/x/main.ts'),'// needle\n');
    assert.ok(typeof reader.within(tree,'../outside')!=='string');
  });
});

test('accepted revision listing names main entries under its declared paths, never candidate edits or escapes',()=>{
  const s=revisionFixture({'tooling/bench/src/main.rs':'fn main(){}\n','tooling/bench/Cargo.toml':'[package]\n','tooling/bench/other.ts':'x\n','docs/records/a.md':'a\n'});
  const id=(bytes:string)=>createHash('sha1').update(bytes).digest('hex');
  withReader(s.open(),(reader:AcceptedRevision)=>{
    const listed=`100644 blob ${id('[package]\n')}\ttooling/bench/Cargo.toml\n100644 blob ${id('fn main(){}\n')}\ttooling/bench/src/main.rs\n`;
    assert.equal(reader.listing(tree,['tooling/bench/src','tooling/bench/Cargo.toml']),listed);
    s.commit({'tooling/bench/src/main.rs':'fn main(){ candidate }\n'});
    assert.equal(reader.listing(tree,['tooling/bench/src','tooling/bench/Cargo.toml']),listed);
    assert.equal(reader.listing(records,['a.md']),`100644 blob ${id('a\n')}\tdocs/records/a.md\n`);
    for(const escape of [['../plan.md'],['a.md','../../tooling/bench/src'],['/etc'],['']])assert.ok(typeof reader.listing(records,escape)!=='string',escape.join(','));
    assert.ok(typeof reader.listing(tree,[])!=='string','an empty list names nothing to list');
  });
});

test('accepted main plan and record edits owe only their declared tree checks',()=>{
  for(const path of stockSelectorFacts.acceptedDocumentation)
    assert.deepEqual(gateSteps(owed([{path,added:true}],undefined,selectorFixture())),TREE_CHECKS,path);
});
