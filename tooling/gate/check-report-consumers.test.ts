import assert from 'node:assert/strict';
import {test,type TestContext} from 'node:test';
import {basename,dirname} from 'node:path';
import {runBatch} from '../differential/check-consumers.ts';
import {projectedCheck,runConsumer} from '../differential/check-command.ts';
import {COMPARED_NOTHING,compiledAnswersVerdict,declineLine,declineSubject,reportCheckFailure} from '../differential/check-report.ts';
import type {CheckRunner} from '../differential/check-report-types.ts';
import {updatedRunRecord} from '../bench/run-recording.ts';
import type {InstrumentResult} from './step-result.ts';
import {commandSample,scriptedCommand} from './command-observations-fixture.ts';
import {rejectLiveTestEffects} from './reject-live-test-effects.ts';
import {environmentFixture,source} from './canonical-environment-fixture.ts';
import {FIXTURE_DEPENDENCY_CACHE} from './cache-capabilities.ts';
import {framedFailureIdentity} from './failure-identity.ts';

const binary='/virtual/compiler',cwd='/virtual',frame='/virtual/instrument.json';
const decoy='  nts  decoy text answer\n  not emitted: NTS4999 decoy text refusal\n';
const command=(mutation='',commands:string[]=[]):CheckRunner=>async (file,args,options)=>{
  assert.equal(file,binary);
  assert.equal(options.env?.[FIXTURE_DEPENDENCY_CACHE],source);
  if(args.includes('--help'))return scriptedCommand(file,{},[],{stdout:'  check        compile, run, and compare against node (--json)\n'});
  assert.ok(args.includes('--json'));
  const name=basename(dirname(args[1]!)),backend=options.env?.NTS_BACKEND;
  commands.push(name);
  const {status,stdout}=report(mutation,name,backend);
  if(mutation==='hang-after-output'||mutation==='mixed'&&name==='hang')
    return scriptedCommand(file,{idleMs:1000},[commandSample(1000)],{stdout});
  if(mutation==='spin'&&name==='spin'){
    assert.ok(options.ownCpuSeconds);
    return scriptedCommand(file,{ownCpuSeconds:0.5},[commandSample(500,{own:50})]);
  }
  return scriptedCommand(file,{},[],{status,stdout,stderr:decoy});
};

function report(mutation:string,name:string,backend?:string):{status:number;stdout:string}{
  const report:Record<string,any> = {version:1,status:'agrees',counts:{functions:1,expected:2,compared:2,unavailable:0,
    runtime_declined:0,timeouts:0,approximated:0,disagreements:0,aborts:0},
    oracle:{expected:2,received:2,complete:true},refusals:[],disagreements:[],aborts:[],error:null};
  let status = 0;
  if (name === 'invalid') {
    report.status='error'; report.counts=null; report.oracle=null;
    report.error={kind:'typecheck',source:null,message:'wording unrelated to the verdict'};
    report.refusals=[{stage:'typecheck',code:'TS2322',message:'invalid input'}]; status=1;
  } else if (name === 'unsupported') {
    report.status='nothing'; Object.assign(report.counts,{functions:0,expected:0,compared:0});
    report.oracle={expected:0,received:0,complete:true};
    report.refusals=[{stage:'lowering',code:'NTS1001',message:'unsupported input'}];
  } else if (mutation?.startsWith('supervisor-')) {
    const mode=mutation;
    report.version=2;report.status='not_measured';status=1;
    report.incomplete=[{kind:mode==='supervisor-runaway'?'runaway':'hung',reason:'owned compiled child stopped',case_index:mode==='supervisor-cleanup'?null:1}];
    if(mode!=='supervisor-cleanup') {report.counts.compared=1;report.counts.timeouts=1;}
    if(mode==='supervisor-wrong-hung') {
      report.status='disagrees';report.counts.disagreements=1;
      report.disagreements=[{compiled:'f 0 1',node:'f 0 2'}];
    }
  } else if (mutation === 'pending' && name === 'control') {
    report.status='pending'; report.counts=null; report.oracle=null;
  } else if (mutation === 'oracle-budget') {
    report.version=3; report.status='error'; report.counts=null; report.oracle=null; report.incomplete=[]; status=1;
    report.error={kind:'oracle_budget',source:'benchmarks/cases/control/case.ts',message:'ORACLE BUDGET: timeout at 60 CPU-s',
      budget:{recorded:true,value:{phase:'execute',outcome:'timeout',bound:60,signal:'SIGKILL',reason:'oracle timed out'}}};
  } else if (mutation === 'unavailable') {
    report.status='all_unavailable'; report.counts.compared=0; report.counts.unavailable=2;
  } else if (mutation === 'contradiction') {
    report.counts.compared=0; report.counts.runtime_declined=2;
  } else if (mutation === 'backend-refusal') {
    report.status='error'; report.counts=null; report.oracle=null;
    report.error={kind:'backend_declined',source:null,message:'backend unavailable'};
    report.refusals=[{stage:'backend',code:'NTS4009',message:'reason from the structured field'}]; status=1;
  } else if (mutation === 'runtime-decline') {
    report.status='all_declined'; report.counts.compared=0; report.counts.runtime_declined=2; status=1;
  } else if (['wrong','wrong-jvm'].includes(mutation)) {
    report.status='disagrees'; report.counts.disagreements=1;
    const changed=mutation==='wrong-jvm' && backend==='jvm';
    report.disagreements=[{compiled:'control at 0 '+(changed?'different':'same'),node:'node answer'}]; status=1;
  } else if (mutation === 'wrong-before-timeout') {
    report.status='disagrees';report.counts.compared=1;report.counts.timeouts=1;report.counts.disagreements=1;
    report.disagreements=[{compiled:'control at 0 wrong',node:'control at 0 right'}];status=1;
  } else if (mutation === 'mixed' && name === 'control') {
    report.status='disagrees'; report.counts.disagreements=1;
    report.disagreements=[{compiled:'control at 0 wrong',node:'control at 0 right'}]; status=1;
  } else if (mutation === 'typecheck') {
    report.status='error'; report.counts=null; report.oracle=null;
    report.refusals=[{stage:'typecheck',code:'TS2304',message:'source type error from a field'}];
    report.error={kind:'typecheck',source:null,message:'source rejected'}; status=1;
  }
  return {status,stdout:mutation==='legacy-text'?'checked 2 cases across 1 function(s)\nagreed on every case':JSON.stringify(report)};
}

function checkOptions(){
  const {run,base,plan,dependencyCache:cache}=environmentFixture();
  return {cwd,compilerIdentity:()=>undefined,env:plan(base,{run,owned:cache.owned}).env};
}
const benchmark='benchmarks/cases/control';
const header=`# nts-benchmark-runs {"version":1,"backend":"jvm","commit":"${'a'.repeat(40)}","compiler":"${'b'.repeat(16)}","under":"benchmarks/cases"}\n`;
const row=(outcome:object)=>`${benchmark}\t${JSON.stringify(outcome)}\n`;
const agree={kind:'agrees'},aborted={kind:'aborted',failure:'the compiled program declined every case'};

function batch(t:TestContext){
  const files=new Map<string,string>();
  rejectLiveTestEffects(t,{filesystem:{
    writeFileSync(path,bytes){
      assert.match(String(path),/^\/virtual\/instrument\.json\.\d+$/);
      files.set(String(path),String(bytes));
    },
    renameSync(from,to){
      assert.equal(to,frame);
      assert.ok(files.has(String(from)));
      files.set(frame,files.get(String(from))!);files.delete(String(from));
    },
  }});
  const runOptions=checkOptions();
  const compiledWeb=[{name:'jvm',backend:'jvm'},{name:'c',backend:'c'},{name:'llvm',backend:'llvm'}];
  let record:string|undefined;
  return {
    record:()=>record,
    setRecord:(value:string|undefined)=>{record=value;},
    async run(mode:Parameters<typeof runBatch>[0],mutation='',names=['control','invalid','unsupported'],config:{recordPending?:boolean;recordedProgram?:boolean;failure?:'setup'|'cleanup';only?:string}={}){
      files.delete(frame);
      let stdout='',stderr='';
      const commands:string[]=[],run=command(mutation,commands);
      const status=await runBatch(mode,config.only,config.recordPending,{
        env:{...runOptions.env,NTS_BIN:binary,NTS_GATE_STEP:mode==='rc'?'rc':'examples',NTS_GATE_STEP_ATTEMPT:'batch',NTS_GATE_STEP_RESULT:frame},
        entries(actual,only,scratch){
          assert.equal(actual,mode);assert.equal(scratch,'/virtual/scratch');assert.equal(only,config.only);
          if(mode==='compiled-web')return compiledWeb.map(entry=>({...entry,consumer:'program',project:'/virtual/control/tsconfig.json'}));
          return names.map(name=>({name,project:`/virtual/${name}/tsconfig.json`,
            fixture:mode==='benchmarks'?`benchmarks/cases/${name}`:`tests/programs/${name}`,
            consumer:mode==='benchmarks'?'benchmark':['invalid','unsupported'].includes(name)?'refusal':'program'}));
        },
        read(path){assert.match(path,/results\/benchmarks\/jvm\/runs\.tsv$/);return record;},
        exists(path){assert.match(String(path),/results\/oracle-counts\/tests\/programs\/control\.json$/);return config.recordedProgram===true;},
        width:()=>1,
        observe(file,entry,env){
          assert.equal(env.NTS_GATE_STEP_RESULT,undefined,'the batch owns the receipt');
          assert.equal(env.NTS_RC,mode==='rc'?'1':undefined);
          return runConsumer(file,entry.project,entry.consumer,{...runOptions,env,timeoutOutcome:true,run});
        },
        createScratch(){if(config.failure==='setup')throw Error('setup control');return '/virtual/scratch';},
        removeScratch(path){assert.equal(path,'/virtual/scratch');if(config.failure==='cleanup')throw Error('cleanup control');},
        log:line=>stdout+=line+'\n',error:line=>stderr+=line+'\n',
        async write(plan,updates){
          const hash='b'.repeat(64);
          const pin={sha:'c'.repeat(40),clean:true,applied:null,binary_sha256:hash};
          record=updatedRunRecord(plan,updates,pin,hash,()=>{assert.ok(record);return record;});
        },
      });
      const receipt=files.get(frame);
      return {status,stdout,stderr,commands,receipt:receipt===undefined?undefined:JSON.parse(receipt) as InstrumentResult};
    },
  };
}

test('a named program disagreement stays loud and cannot accept another fixture or failure kind',async t=>{
  const {run}=batch(t);
  for(const mode of ['programs','rc'] as const){
    const accepted=await run(mode,'wrong',['typed-array-aliasing'],{only:'typed-array-aliasing'});
    assert.equal(accepted.status,0,accepted.stdout+accepted.stderr);
    assert.match(accepted.stdout,/DIS  typed-array-aliasing: disagrees/);
    assert.match(accepted.stdout,/allowed disagreement typed-array-aliasing: node 26 answers 302/);
    assert.equal((await run(mode,'wrong',['control'],{only:'control'})).status,1);
    assert.equal((await run(mode,'typecheck',['typed-array-aliasing'],{only:'typed-array-aliasing'})).status,1);
    const step = mode === 'rc' ? 'rc' : 'examples';
    const red = await run(mode,'wrong',['control','typed-array-aliasing','unsupported']);
    assert.deepEqual(framedFailureIdentity(step,red.stdout), [
      JSON.stringify(['disagrees','tests/programs/control','c',JSON.stringify(['control at 0 same','node answer'])]),
    ]);
    for (const selected of [
      await run(mode,'wrong',['control'],{only:'control'}),
      await run(mode,'wrong',['control'],{failure:'cleanup'}),
      await run(mode,'supervisor-wrong-hung',['control']),
      await run(mode,'wrong-before-timeout',['control']),
    ]) assert.equal(framedFailureIdentity(step,selected.stdout),undefined);
  }
});

function projected(mutation:string,projection:'compiled-answers'|'backend-refusals',backend?:string){
  const options=checkOptions();
  return projectedCheck(binary,'/virtual/control/tsconfig.json',projection,{
    ...options,run:command(mutation),env:{...options.env,NTS_BACKEND:backend},
  });
}

test('declines.sh reads backend-stage fields and keeps runtime declines separate',async t=>{
  rejectLiveTestEffects(t);
  const project=(mutation:string)=>projected(mutation,'backend-refusals');
  const refusals=await project('backend-refusal');
  assert.deepEqual(refusals,['NTS4009 reason from the structured field']);
  assert.equal(declineLine('control',refusals),'control                    NTS4009 reason from the structured field');
  assert.deepEqual(await project('runtime-decline'),[]);
  assert.equal(declineLine('control',[]),undefined,'silence when nothing declines');
  assert.equal(declineLine('two',['NTS4009 first\nwrapped','NTS4010 second']),`${'two'.padEnd(26)} NTS4009 first`);
  for(const mutation of ['legacy-text','contradiction'])await assert.rejects(()=>project(mutation));
});

test('declines.sh asks every example and bench config by name, and never the refusal fixtures',()=>{
  assert.equal(declineSubject('tests/programs/closures/tsconfig.json'),'closures');
  assert.equal(declineSubject('target/bench/fannkuch.tsconfig.json'),'fannkuch');
  for(const config of ['tests/programs/invalid/tsconfig.json','tests/programs/unsupported/tsconfig.json'])
    assert.equal(declineSubject(config),undefined,config);
  // Control: a name merely containing the word is asked.
  assert.equal(declineSubject('tests/programs/invalid-dates/tsconfig.json'),'invalid-dates');
});

test('agrees-with-c.sh maps each comparison to its exit and message',async t=>{
  rejectLiveTestEffects(t);
  const answers=async (mutation:string,backend:string)=>(await projected(mutation,'compiled-answers',backend)).map(line=>line+'\n').join('');
  const compare=async (mutation:string,rows?:number)=>compiledAnswersVerdict(await answers(mutation,'c'),await answers(mutation,'jvm'),rows);
  // Agreed: both backends answer the same wrong-by-node line.
  const agreed=await compare('wrong');
  assert.deepEqual(agreed,{status:0,stdout:['C answered 1 case(s) node called wrong, the JVM 1',
    'the two backends answer identically where node does not'],stderr:[]});
  // Disagreed: the C-only line is -, the JVM-only line +.
  const disagreed=await compare('wrong-jvm');
  assert.deepEqual(disagreed,{status:1,stdout:['C answered 1 case(s) node called wrong, the JVM 1'],stderr:[
    'the two backends disagree with each other on 2 line(s):','+"control at 0 different"','-"control at 0 same"']});
  // Compared nothing: zero answers on both sides is a failure, never a pass.
  const nothing=await compare('');
  assert.deepEqual(nothing,{status:1,stdout:['C answered 0 case(s) node called wrong, the JVM 0'],stderr:[COMPARED_NOTHING]});
  assert.equal(COMPARED_NOTHING,'no case reached the uncovered space -- this run compared nothing');
  for(const mutation of ['legacy-text','contradiction'])await assert.rejects(()=>compare(mutation));
});

test('a compiled-answers run whose cleanup failed keeps its not-measured kind and exit',async t=>{
  rejectLiveTestEffects(t);
  const failure=(mutation:string,projection:'compiled-answers'|'backend-refusals'='compiled-answers')=>
    projected(mutation,projection,'c').then(()=>assert.fail(mutation),(error:Error&{kind?:string})=>error);
  // A supervisor whose cleanup failed after every answer, a hung call, and a
  // hung call after a completed wrong answer: each leaves the compiled answers
  // incomplete, so each is hung and exits 124, not a tooling-setup fault.
  for(const mutation of ['supervisor-cleanup','supervisor-hung','supervisor-wrong-hung']){
    const error=await failure(mutation);
    assert.deepEqual([error.constructor.name,error.kind,reportCheckFailure(error,{})],['CommandNotMeasuredError','hung',124],mutation);
  }
  // Control: a malformed report is the instrument's own setup fault.
  const malformed=await failure('legacy-text');
  assert.deepEqual([malformed.kind,reportCheckFailure(malformed,{})],['tooling-setup',124]);
  // Control: backend availability after a completed wrong answer is measured.
  assert.deepEqual(await projected('supervisor-wrong-hung','backend-refusals','jvm'),[]);
});

test('compiled answers compare as multisets in code-unit order, with a bound that names itself',()=>{
  // Order of arrival does not decide agreement, nor does a shell locale.
  assert.equal(compiledAnswersVerdict('"b"\n"a"\n','"a"\n"b"\n').status,0);
  assert.deepEqual(compiledAnswersVerdict('"B"\n"a"\n','"a"\n').stderr,['the two backends disagree with each other on 1 line(s):','-"B"']);
  // A line twice on one side and once on the other is a difference.
  const duplicated=compiledAnswersVerdict('"x"\n"x"\n','"x"\n');
  assert.deepEqual([duplicated.status,duplicated.stderr],[1,['the two backends disagree with each other on 1 line(s):','-"x"']]);
  const c='"1"\n"2"\n"3"\n';
  assert.deepEqual(compiledAnswersVerdict(c,'',1).stderr,['the two backends disagree with each other on 3 line(s):','-"1"',
    '... 2 more (NTS_AGREE_ROWS=0 for all)']);
  assert.deepEqual(compiledAnswersVerdict(c,'',0).stderr.slice(1),['-"1"','-"2"','-"3"']);
  assert.equal(compiledAnswersVerdict(c,'').stderr.length,4,'twenty rows by default');
  assert.throws(()=>compiledAnswersVerdict(c,'',-1),/row bound/);
});

for(const [mode,script] of [['programs','gate.sh'],['rc','rc.sh']] as const){
  test(`${script} reads structured dispositions and refuses text/field mutations`,async t=>{
    const {run}=batch(t);
    assert.equal((await run(mode)).status,0);
    for(const mutation of ['legacy-text','contradiction'])assert.notEqual((await run(mode,mutation)).status,0,mutation);
    const unavailable=await run(mode,'unavailable');
    assert.match(unavailable.stdout,/no compiled bindings were available/);
    assert.notEqual(unavailable.status,0,'a corpus with no compared example cannot pass');
  });
}

test('bench-agree holds completed runs to their records and preserves pending and accepted bytes',async t=>{
  const b=batch(t),run=(mutation='',recordPending=false)=>b.run('benchmarks',mutation,['control'],{recordPending});
  const pending=await run('wrong');
  assert.equal(pending.status,0);assert.deepEqual(pending.commands,[]);
  assert.match(pending.stdout,/pending: benchmarks\/cases\/control is not recorded in results\/benchmarks\/jvm\/runs\.tsv yet/);
  b.setRecord(header+row(agree));
  const holds=await run();assert.equal(holds.status,0);assert.match(holds.stdout,/1 as recorded/);
  const budget=await run('oracle-budget');
  assert.equal(budget.status,0);
  assert.match(budget.stdout,/^ORACLE BUDGET benchmarks\/cases\/control: ORACLE BUDGET: timeout at 60 CPU-s$/m);
  assert.match(budget.stdout,/0 as recorded, 0 accepted, 0 changed/);assert.doesNotMatch(budget.stdout,/pending:/);
  assert.equal(b.record(),header+row(agree));
  for(const mutation of ['legacy-text','contradiction'])assert.notEqual((await run(mutation)).status,0);
  const worse=await run('runtime-decline');
  assert.equal(worse.status,1);
  assert.match(worse.stdout,/^REGRESSED  benchmarks\/cases\/control: \{"kind":"agrees"\} -> \{"kind":"aborted","failure":"the compiled program declined every case"\}$/m);
  b.setRecord(header+row(aborted));
  const loud=await run('runtime-decline');assert.equal(loud.status,0);assert.match(loud.stdout,/1 as recorded/);
  assert.equal((await run('wrong')).status,1,'an abort that became a wrong answer got worse');
  const better=await run();assert.equal(better.status,0);
  assert.match(better.stdout,/improved, record pending: benchmarks\/cases\/control in \S+: \{"kind":"aborted"/);
  const refused=await run('wrong',true);assert.equal(refused.status,1);
  assert.match(refused.stdout,/not recorded: 1 recorded run\(s\) changed/);
  assert.equal(b.record(),header+row(aborted));
  assert.equal((await run('',true)).status,0);assert.equal(b.record(),header+row(agree));
  b.setRecord(undefined);
  assert.equal((await run('',true)).status,0);
  assert.equal(b.record()?.split('\n')[1],row(agree).trimEnd());assert.match(b.record()??'',/"commit":"c{40}"/);
});

test('gate.sh lists a program with no oracle record as pending, and fails one with a record',async t=>{
  const {run}=batch(t);
  const pending=await run('programs','pending',['control','second']);
  assert.equal(pending.status,0);
  assert.match(pending.stdout,/pending: tests\/programs\/control is not recorded in results\/oracle-counts\/tests\/programs\/control\.json yet/);
  assert.match(pending.stdout,/^1 of 1 agree with node$/m);
  const contradicted=await run('programs','pending',['control','second'],{recordedProgram:true});
  assert.equal(contradicted.status,1);
  assert.match(contradicted.stdout,/DIS  control: reported pending, but results\/oracle-counts\/tests\/programs\/control\.json exists/);
});

test('the sweep requires structured completed comparisons',async t=>{
  rejectLiveTestEffects(t);
  const runOptions=checkOptions();
  const consume=(mutation:string)=>runConsumer(binary,'/virtual/control/tsconfig.json','program',{...runOptions,run:command(mutation)});
  assert.equal((await consume('')).exitCode,0);
  assert.notEqual((await consume('unavailable')).exitCode,0);
  for(const mutation of ['legacy-text','contradiction'])await assert.rejects(()=>consume(mutation));
});

test('compiled Web-platform checks require structured completed comparisons in every column',async t=>{
  const {run}=batch(t);
  assert.equal((await run('compiled-web')).status,0);
  for(const mutation of ['unavailable','legacy-text','contradiction'])assert.notEqual((await run('compiled-web',mutation)).status,0);
});

test('the gate holds a hung check and retains a completed failure before a hang',async t=>{
  const {run}=batch(t);
  const hung=await run('programs','hang-after-output',['control']);
  assert.equal(hung.status,124);assert.doesNotMatch(hung.stdout,/^DIS/m);
  assert.deepEqual([hung.receipt?.kind,hung.receipt?.verdict,hung.receipt?.completedFailures??0],['hung','NOT RUN',0]);
  const mixed=await run('programs','mixed',['control','hang']);
  assert.equal(mixed.status,1);assert.match(mixed.stdout,/DIS  control/);assert.match(mixed.stdout,/NOT MEASURED hang/);
  assert.deepEqual([mixed.receipt?.kind,mixed.receipt?.verdict,mixed.receipt?.completedFailures],['hung','FAIL',1]);
  assert.equal(framedFailureIdentity('examples',mixed.stdout),undefined);
  const malformed=await run('programs','legacy-text',['control']);
  assert.equal(malformed.status,124);
  assert.deepEqual([malformed.receipt?.kind,malformed.receipt?.verdict],['tooling-setup','INSTRUMENT']);
});

test('the gate owns typed per-call stops including cleanup after all answers',async t=>{
  const {run}=batch(t);
  for(const mutation of ['supervisor-hung','supervisor-cleanup']){
    const result=await run('programs',mutation,['control']);
    assert.equal(result.status,124);assert.deepEqual([result.receipt?.kind,result.receipt?.verdict],['hung','NOT RUN']);
  }
  const timedOut=await run('programs','supervisor-runaway',['control']);
  assert.equal(timedOut.status,1);
  assert.match(timedOut.stdout,/^TIMEOUT  control \(run\): owned compiled child stopped$/m);assert.equal(timedOut.receipt,undefined);
  assert.deepEqual(framedFailureIdentity('examples',timedOut.stdout),['["timeout","tests/programs/control","c","run","1"]']);
  const red=await run('programs','supervisor-wrong-hung',['control']);
  assert.equal(red.status,1);
  assert.match(red.stdout,/owned compiled child stopped/);assert.equal(red.receipt,undefined);
});

test('a check past its compile bound is a recorded timeout, red and named, with no hold; the next case runs',async t=>{
  const {run}=batch(t);
  const result=await run('programs','spin',['spin','control']);
  assert.equal(result.status,1);
  assert.match(result.stdout,/^TIMEOUT  spin \(compile\): .*used its 0\.5 s CPU bound/m);
  assert.match(result.stdout,/^1 of 2 agree with node$/m);assert.deepEqual(result.commands,['spin','control']);
  assert.equal(result.receipt,undefined);
});

test('the batch publishes typed setup and cleanup failures',async t=>{
  const {run}=batch(t);
  for(const failure of ['setup','cleanup'] as const){
    const result=await run('programs','',['control'],{failure});
    assert.equal(result.status,124);
    assert.deepEqual([result.receipt?.kind,result.receipt?.verdict],[`tooling-${failure}`,'INSTRUMENT']);
  }
});
