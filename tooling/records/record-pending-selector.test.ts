import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {join,relative} from 'node:path';
import {test} from 'node:test';
import {rejectLiveTestEffects} from '../gate/reject-live-test-effects.ts';
import {selectorRecordFamily} from '../gate/rust-selector-record-family.ts';
import {RUST_SELECTOR_RECORD,encodeRustSelectorRecord,parseRustSelectorRecord} from '../gate/rust-selector-record.ts';
import {
  RUST_SELECTOR_CASE,parseWriteArguments,selectorDirtyEntries,selectorRecordOperations,selectorSourceFence,type DirtyEntry,
} from '../gate/rust-selector-write.ts';
import {parseDelta,serializeDelta} from './delta.ts';
import {createRecorder,type RecordFamily,type RecordStorage,type Runner} from './recorder-core.ts';

const ROOT='/selector-fixture';
const DELTA='/selector-run/delta.json';
const HEAD='1'.repeat(40);
const INPUT='docs/runtime-input.txt';
const TYPES='results/tooling-types/diagnostics.json';
const EARLIER='earlier-case';
const sha256=(text:string)=>createHash('sha256').update(text).digest('hex');
const sdkHash='0'.repeat(64);

function projection(input:string){
  const file=(path:string,text:string)=>({path:{root:'source' as const,path},mode:0o100644,bytes:Buffer.byteLength(text),sha256:sha256(text)});
  return encodeRustSelectorRecord({
    version:1,schemaSha256:'',keySha256:'',targetsSha256:'',targets:[],
    key:{
      engine:[],declarations:file(RUST_SELECTOR_CASE,'declarations'),cargo:{inputs:[],targets:[]},
      sdk:{version:'fixture',rootPackageSha256:sdkHash,packageSha256:sdkHash,nativeSha256:sdkHash,nativePackageSha256:sdkHash},
      files:[file(INPUT,input)],facts:[],projects:[],candidates:[],populations:[],
    },
  });
}

function repository(){
  const committed=new Map([
    [TYPES,'{"version":2,"projects":{}}\n'],
    [INPUT,'the committed next runtime input\n'],
    [RUST_SELECTOR_RECORD,JSON.stringify(projection('the preceding committed input\n'))],
  ]);
  const working=new Map(committed);
  const renames=new Map<string,string>();
  const read=(path:string)=>working.get(relative(ROOT,path))??null;
  const write=(path:string,text:string)=>{working.set(relative(ROOT,path),text);};
  const storage:RecordStorage={
    read:path=>{const text=read(path);return text===null?null:Buffer.from(text);},
    write,
    remove:path=>{working.delete(relative(ROOT,path));},
    head:()=>HEAD,
    committed:(_root,file)=>committed.get(file)??null,
    delta:(path,value)=>write(path,serializeDelta(value)),
  };
  const source={revision:HEAD,projection:projection(committed.get(INPUT)!)};
  const selector=selectorRecordOperations<typeof source>({
    fence:(root,writes,operation)=>selectorSourceFence(root,false,writes,{
      state:()=>{
        const paths=new Set([...committed.keys(),...working.keys()]);
        const staged=[...renames].flatMap(([from,to])=>{
          paths.delete(from);paths.delete(to);
          return selectorDirtyEntries(`2 R. N... 100644 100644 100644 ${HEAD} ${HEAD} R100 ${to}\0${from}\0`);
        });
        const dirty:DirtyEntry[]=[...paths].filter(path=>working.get(path)!==committed.get(path))
          .map(path=>({path,content:working.has(path)&&committed.has(path)}));
        return {head:HEAD,dirty:[...dirty,...staged]};
      },
      committed:operation=>operation(source),
      declarations:()=>true,
      observe:(_source,operation)=>operation(()=>{}),
      changedQueries:()=>false,
      digest:path=>sha256(working.get(path)!),
      sameRoot:()=>{},
    },operation),
    declarations:()=>true,
    exists:path=>read(path)!==null,
    load:(source,path)=>{
      const text=read(path)!,record=parseRustSelectorRecord(JSON.parse(text)),digest=sha256(text);
      if(record.keySha256===source.projection.keySha256)return {state:'key-current',record,sha256:digest};
      return {state:'pending',record,sha256:digest,pending:{kind:'file',path:INPUT,reason:'committed input changed'}};
    },
    verify:(_source,_root,path,observe,report)=>{
      observe(parseRustSelectorRecord(JSON.parse(read(path)!)));
      report('pending against the supplied committed projection');
      return 'pending';
    },
    build:source=>source.projection,
    publish:(path,record)=>write(path,JSON.stringify(record)),
    current:(source,record)=>source.projection.keySha256===record.keySha256,
  });
  const family=selectorRecordFamily({read,exists:path=>read(path)!==null,pending:selector.rustSelectorPending,sourceKey:selector.rustSelectorSourceKey});
  return {
    storage,family,selector,
    read:(file:string)=>read(join(ROOT,file)),
    put:(file:string,text:string)=>write(join(ROOT,file),text),
    reset(file?:string){
      if(file){working.set(file,committed.get(file)!);return;}
      renames.clear();
      working.clear();
      for(const [path,text] of committed)working.set(path,text);
    },
    move(from:string,to:string){working.set(to,working.get(from)!);working.delete(from);renames.set(from,to);},
    delta:()=>parseDelta(read(DELTA)!),
  };
}

/** A family that writes one improvement into a tracked record, as type-checks does. */
function earlier(record:string):RecordFamily{
  return {pending:()=>[{name:EARLIER,record}],files:()=>[record],records:()=>[record],runs:()=>[['earlier']],
    audit:()=>[EARLIER+' (improved)'],rows:()=>null,changes:(kind,file,before,after)=>[{kind,record:file,case:EARLIER,key:EARLIER,before,after}],
    validate:()=>{},merge:(_file,_text,rows)=>rows[0]!.after,sourceDigests:(_root,names)=>new Map(names.map(name=>[name,'earlier sources']))};
}
type Repository=ReturnType<typeof repository>;
function recorder(f:Repository,record:string){
  return createRecorder({first:{family:earlier(record),steps:[],part:'core'},'rust-selector':{family:f.family,steps:['records'],part:'core'}},undefined,{},f.storage);
}
function runner(f:Repository,record:string,text:string,seen:string[][]=[]):Runner{
  return (args,root)=>{
    assert.equal(root,ROOT);
    seen.push(args);
    if(args[0]==='earlier')f.put(record,text);
    else {
      assert.equal(args[0],'tooling/gate/rust-selector-write.ts');
      f.selector.recordRustSelector(root,parseWriteArguments(args.slice(1)));
    }
    return 0;
  };
}

test('a records run writes the Rust selector rows after an earlier family records an improvement, and both apply',async t=>{
  rejectLiveTestEffects(t);
  const f=repository(),lines:string[]=[],seen:string[][]=[],records=recorder(f,TYPES);
  assert.equal(f.selector.rustSelectorPending(ROOT),true,'the committed input change makes the selector pending');
  const before=f.read(RUST_SELECTOR_RECORD);
  assert.equal(records.recordPending(ROOT,['first','rust-selector'],runner(f,TYPES,'{"version":2,"projects":{"improved":{}}}\n',seen),line=>lines.push(line),new Map(),DELTA),0,lines.join('\n'));
  assert.notEqual(f.read(RUST_SELECTOR_RECORD),before,'the selector record was rewritten');
  assert.equal(f.selector.rustSelectorPending(ROOT),false,'the rewritten record is current; the dirty earlier record is outside its inputs');
  const selector=seen.find(args=>args[0]!=='earlier')!;
  assert.ok(selector.includes('--run-written')&&selector.some(arg=>arg.endsWith(':'+TYPES)),'the writer receives the run ledger: '+selector.join(' '));
  const carried=f.delta();
  assert.deepEqual(carried.rows.map(row=>row.record),[TYPES,RUST_SELECTOR_RECORD]);
  const recorded=f.read(RUST_SELECTOR_RECORD);f.reset();
  const applied:string[]=[];
  assert.deepEqual(await records.applyDelta(ROOT,carried,{say:line=>applied.push(line)}),{applied:2,already:0,skipped:0},applied.join('\n'));
  assert.equal(f.read(RUST_SELECTOR_RECORD),recorded);
  assert.equal(f.selector.rustSelectorPending(ROOT),false);
});

test('a declared selector input written earlier in the same run is a delta row; at apply the selector row beside it is skipped',async t=>{
  rejectLiveTestEffects(t);
  const f=repository(),lines:string[]=[],records=recorder(f,INPUT);
  assert.equal(records.recordPending(ROOT,['first','rust-selector'],runner(f,INPUT,'bytes the earlier family recorded\n'),line=>lines.push(line),new Map(),DELTA),0,lines.join('\n'));
  const carried=f.delta();
  assert.deepEqual(carried.rows.map(row=>row.record),[INPUT,RUST_SELECTOR_RECORD]);
  assert.throws(()=>f.selector.rustSelectorPending(ROOT),/requires committed source inputs/);
  f.reset(INPUT);
  assert.equal(f.selector.rustSelectorPending(ROOT),false,'the recorded selector row is current for the committed source');
  f.reset();
  const committed=f.read(RUST_SELECTOR_RECORD),applied:string[]=[],refused:string[]=[];
  f.put(INPUT,'a hand edit in the applying tree\n');
  assert.deepEqual(await records.applyDelta(ROOT,carried,{say:line=>refused.push(line)}),{applied:0,already:0,skipped:2},refused.join('\n'));
  assert.ok(refused.some(line=>line.startsWith('  skipped '+RUST_SELECTOR_RECORD)&&line.includes('requires committed source inputs')),refused.join('\n'));
  f.reset(INPUT);
  assert.deepEqual(await records.applyDelta(ROOT,carried,{say:line=>applied.push(line)}),{applied:1,already:0,skipped:1},applied.join('\n'));
  assert.ok(applied.some(line=>line.startsWith('  applied '+INPUT)),applied.join('\n'));
  assert.ok(applied.some(line=>line.startsWith('  skipped '+RUST_SELECTOR_RECORD)&&line.includes('its key observes '+INPUT+', which another row of this delta changes')),applied.join('\n'));
  assert.equal(f.read(RUST_SELECTOR_RECORD),committed,'the selector record bytes are unchanged');
});

test('hand dirt on a declared input refuses, even where the run then also writes that input',t=>{
  rejectLiveTestEffects(t);
  const f=repository(),lines:string[]=[],messages:string[]=[];
  f.put(INPUT,'a hand edit before the run\n');
  assert.throws(()=>f.selector.rustSelectorPending(ROOT),/requires committed source inputs/);
  assert.throws(()=>f.selector.checkRustSelectorRecord(ROOT,line=>messages.push(line)),/requires committed source inputs/);
  assert.throws(()=>f.selector.recordRustSelector(ROOT),/requires committed source inputs/);
  const before=f.read(RUST_SELECTOR_RECORD);
  assert.equal(recorder(f,INPUT).recordPending(ROOT,['first','rust-selector'],runner(f,INPUT,'bytes the earlier family recorded\n'),line=>lines.push(line)),1);
  assert.ok(lines.some(line=>line.includes('rust-selector: REFUSED')&&line.includes('requires committed source inputs')),lines.join('\n'));
  assert.equal(f.read(RUST_SELECTOR_RECORD),before,'no selector record was written');
  f.reset(INPUT);
  f.put(TYPES,'{"version":2,"projects":{"hand":{}}}\n');
  assert.equal(f.selector.rustSelectorPending(ROOT),true);
  f.move(INPUT,'docs/moved-input.txt');
  assert.throws(()=>f.selector.rustSelectorPending(ROOT),/requires committed source inputs/);
  assert.equal(messages.length,0);
});

test('a family whose pending question fails is its own problem; the others still record',t=>{
  rejectLiveTestEffects(t);
  const f=repository(),lines:string[]=[];
  const failed={...earlier('unused'),pending:()=>{throw Error('supplied pending failure');}};
  const {recordPending}=createRecorder({first:{family:failed,steps:[],part:'core'},second:{family:earlier(TYPES),steps:[],part:'core'}},undefined,{},f.storage);
  f.storage.remove(join(ROOT,TYPES));
  assert.equal(recordPending(ROOT,['first','second'],runner(f,TYPES,'{"version":2,"projects":{"later":{}}}\n'),line=>lines.push(line),new Map(),DELTA),1);
  assert.ok(lines.some(line=>line.includes('first: REFUSED finding its pending cases: supplied pending failure')),lines.join('\n'));
  assert.deepEqual(f.delta().rows.map(row=>row.record),[TYPES]);
});
