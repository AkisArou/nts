// Every calling context whose stage-2 memory home differs from today's
// placement, over the registered corpora, with the facts that decided it.
//
//   NTS_BIN=<pinned nts> node tooling/gate/admit.ts --key memory-comparison -- \
//     node tooling/records/memory-comparison.ts --out <dir> [--jobs <n>] [--corpus <name>[,<name>]] [<project> ...]
//
// The migration check of docs/foundations/memory.md ("The one memory
// analysis"): each project of tests/memory, tests/programs and
// benchmarks/cases is prepared on C and LLVM, without counting (NoGC) and
// with it (RC), the way its own harness prepares it, and `nts regions
// --compare` projects the comparison `hir::memory` already publishes. The
// comparison is not the definition of right: each cause it groups is
// explained in the record that cites the run.
//
// The output directory receives:
//   configurations.tsv     one row per project and preparation: compared, or
//                          unavailable with the compiler's reason. Never silence.
//   differences.jsonl.gz   every difference with its witness and the lifetime
//                          proofs it rests on
//   causes.tsv             the differences grouped by cause, with counts by
//                          corpus and preparation and an example site
//   obligations.tsv        every obligation the differing contexts carry, by
//                          today's homes, kind and detail class: the proofs
//                          each stage-2 heap home still lacks
//   summary.json           the compiler, its digest and the totals
// A malformed projection is an instrument failure; it stops the run.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {existsSync,mkdirSync,mkdtempSync,readdirSync,readFileSync,rmSync,writeFileSync} from 'node:fs';
import {join,relative as relativePath,resolve} from 'node:path';
import {gzipSync} from 'node:zlib';
import {fileURLToPath} from 'node:url';
import {activeCommand} from '../gate/active-command.ts';
import {projectFor} from '../bench/compile-producer.ts';
import {dataDirectory} from '../gate/reader-inputs/main.ts';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {CENSUS_WIRE_KINDS} from './memory-census.ts';
import {provenanceOf} from '../conformance/pin-provenance.ts';

const ROOT=fileURLToPath(new URL('../..',import.meta.url));
const relative=(url:URL)=>relativePath(ROOT,fileURLToPath(url));
/** Each corpus, and the roots its own harness prepares it with. */
export const CORPORA=[
 // tooling/memory/run.sh: a closed executable rooted at `work`.
 {name:'memory',directory:relative(dataDirectory(new URL('../../tests/memory/',import.meta.url))),flags:['--main','--entry','work']},
 // The differential harness: the library contract's default roots.
 {name:'programs',directory:relative(dataDirectory(new URL('../../tests/programs/',import.meta.url))),flags:[]},
 // nts-bench and the memory census: `work` and module evaluation.
 {name:'benchmarks',directory:relative(dataDirectory(new URL('../../benchmarks/cases/',import.meta.url))),flags:['--main','--entry','work']},
] as const;
export type CorpusName=typeof CORPORA[number]['name'];
export const PREPARATIONS=[
 {backend:'c',provider:'nogc'},{backend:'c',provider:'rc'},{backend:'llvm',provider:'nogc'},{backend:'llvm',provider:'rc'},
] as const;
export type Preparation=typeof PREPARATIONS[number];
export const COMPARISON_VERSION=3;
export const COMPARISON_WIRE_KINDS={
 agreement:['conservative','proved','unmapped'],
 edge:['scope','exposure','stored','joined'],
 root:['scope','returned','outside','unknown','joined'],
 // Today's homes, as the comparison observes them in each emitted variant.
 today:['frame','call-region','host','heap'],
} as const;

type ObjectValue=Record<string,unknown>;
function object(value:unknown):ObjectValue{assert.ok(value!==null&&typeof value==='object'&&!Array.isArray(value),'placement comparison: expected object');return value as ObjectValue;}
function fields(row:ObjectValue,names:string):void{assert.deepEqual(Object.keys(row).sort(),names.split(' ').sort(),'foreign placement comparison fields');}
function list(value:unknown):unknown[]{assert.ok(Array.isArray(value),'placement comparison: expected array');return value;}
function text(value:unknown):string{assert.equal(typeof value,'string','placement comparison: expected string');return value as string;}
function optionalText(value:unknown):string|null{return value===null?null:text(value);}
function count(value:unknown):number{assert.ok(Number.isSafeInteger(value)&&Number(value)>=0,'placement comparison: expected nonnegative count');return Number(value);}
function kind(value:unknown,allowed:readonly string[],what:string):string{const spelled=text(value);assert.ok(allowed.includes(spelled),`unknown placement comparison ${what}: ${spelled}`);return spelled;}
function reason(value:unknown):string{
 const row=object(value),spelled=kind(row.kind,CENSUS_WIRE_KINDS.reason,'reason');fields(row,'kind detail');
 assert.ok(CENSUS_WIRE_KINDS.detailedReason.includes(spelled)?typeof row.detail==='string':row.detail===null,'placement comparison reason detail');return spelled;
}
function location(value:unknown,sources:ReadonlySet<number>):void{const row=object(value);fields(row,'file start end');assert.ok(sources.has(count(row.file)),'unknown comparison source');assert.ok(count(row.start)<=count(row.end));}
function hold(value:unknown):void{const row=object(value);fields(row,'slot holder');text(row.slot);text(row.holder);}

export type Difference={
 id:{function:string;value:number;storage:string};
 origin:ObjectValue;context_id:number;context:string;
 agreement:'conservative'|'proved'|'unmapped';
 home:string;owner:string|null;reason:{kind:string;detail:string|null}|null;
 /** The site's one home, joined over its contexts: what the agreement judges. */
 placement:{home:string;owner:string|null;reason:{kind:string;detail:string|null}|null;contexts:number;deciding:string|null};
 today:{function:string;home:string}[];today_unknown:string|null;
 witness:{obligations:{kind:string;detail:string|null}[];multiplicity:{kind:string;limit:number|null;witness:string};retention_frontier:string;
  edge:{kind:string;hold:{slot:string;holder:string}|null};root:{kind:string;holder:string|null;detail:string|null;reason:{kind:string;detail:string|null}|null};
  holders:{slot:string;holder:string}[];proofs:number[]};
};
export type Proof={id:number;object:string;bound:string;causes:number[];edge:string};
export type StringStorage={id:Difference['id'];context_id:number;context:string;units:number};
export type Comparison={schema:number;failure:{kind:string;detail:string|null}|null;comparison_failure:string|null;complete_inputs:boolean;contexts:number;agreeing:number;differences:Difference[];string_storage:StringStorage[];proofs:Proof[]};
export type Observation={preparation:string;sources:unknown[];uncompiled_functions:number;comparison:Comparison};

/** The wire contract, and every agreement against the homes it compares. */
export function validateComparison(value:unknown,preparation:Preparation):Observation{
 const envelope=object(value),comparison=object(envelope.comparison);
 fields(envelope,'preparation sources uncompiled_functions comparison');
 fields(comparison,'schema failure comparison_failure complete_inputs contexts agreeing differences string_storage proofs');
 assert.equal(envelope.preparation,`preparation: backend=${preparation.backend} provider=${preparation.provider==='rc'?'ReferenceCounting':'NoGc'}`,'foreign placement comparison preparation');
 count(envelope.uncompiled_functions);
 assert.equal(comparison.schema,COMPARISON_VERSION,'foreign placement comparison version');
 if(comparison.failure!==null)reason(comparison.failure);
 optionalText(comparison.comparison_failure);assert.equal(typeof comparison.complete_inputs,'boolean');
 const sources=new Set<number>();
 for(const value of list(envelope.sources)){const source=object(value),id=count(source.id);fields(source,'id uri digest');assert.ok(!sources.has(id));sources.add(id);text(source.uri);assert.equal(list(source.digest).length,16);}
 const proofs=new Map<number,number[]>();
 for(const value of list(comparison.proofs)){
  const proof=object(value),id=count(proof.id);fields(proof,'id object bound causes edge');text(proof.object);text(proof.bound);text(proof.edge);
  assert.ok(!proofs.has(id),'duplicate comparison proof');proofs.set(id,list(proof.causes).map(count));
 }
 for(const causes of proofs.values())for(const cause of causes)assert.ok(proofs.has(cause),'a comparison proof rests on an unpublished proof');
 const stringStorage=new Set<string>();
 for(const value of list(comparison.string_storage)){
  const witness=object(value),id=object(witness.id);
  fields(witness,'id context_id context units');fields(id,'function value storage');
  assert.equal(id.storage,'call_result','a string capacity is a call-result proof');
  const key=JSON.stringify([text(id.function),count(id.value),count(witness.context_id)]);
  assert.ok(!stringStorage.has(key),'duplicate string storage witness');stringStorage.add(key);
  text(witness.context);assert.ok(count(witness.units)<=128,'a string capacity is at most 128 UTF-16 units');
 }
 assert.ok(stringStorage.size<=count(comparison.contexts),'more storage proofs than contexts');
 assert.ok(comparison.failure===null||stringStorage.size===0,'failed analysis published a storage proof');
 const differences=list(comparison.differences),keys=new Set<string>();
 assert.equal(differences.length,count(comparison.contexts)-count(comparison.agreeing),'every context that does not agree is listed');
 for(const value of differences){
  const row=object(value),id=object(row.id),origin=object(row.origin),witness=object(row.witness);
  fields(row,'id origin context_id context agreement home owner reason placement today today_unknown witness');fields(id,'function value storage');
  fields(origin,'location scope inline_chain async_parent generated');fields(witness,'obligations multiplicity retention_frontier edge root holders proofs');
  text(id.function);count(id.value);kind(id.storage,CENSUS_WIRE_KINDS.storage,'storage');
  location(origin.location,sources);for(const at of list(origin.inline_chain))location(at,sources);if(origin.async_parent!==null)location(origin.async_parent,sources);
  const key=JSON.stringify([id,count(row.context_id)]);assert.ok(!keys.has(key),'duplicate comparison context');keys.add(key);text(row.context);
  const agreement=kind(row.agreement,COMPARISON_WIRE_KINDS.agreement,'agreement'),home=kind(row.home,CENSUS_WIRE_KINDS.home,'home');
  assert.ok(home==='region'?typeof row.owner==='string':row.owner===null,'a region names its owner, nothing else does');
  if(home==='heap')reason(row.reason);else assert.equal(row.reason,null,'only a heap home has a reason');
  // The site's placement is the join of its contexts' homes: frame only if
  // every context is frame, heap whenever one is, and a context whose own home
  // differs names the context that decided it, or has no single proof.
  const placement=object(row.placement);fields(placement,'home owner reason contexts deciding');
  const placed=kind(placement.home,CENSUS_WIRE_KINDS.home,'placement home');
  assert.ok(placed==='region'?typeof placement.owner==='string':placement.owner===null,'a region placement names its owner, nothing else does');
  const placedReason=placed==='heap'?reason(placement.reason):(assert.equal(placement.reason,null,'only a heap placement has a reason'),null);
  assert.ok(count(placement.contexts)>=1,'a placement joins at least one context');
  const deciding=optionalText(placement.deciding);
  if(home==='heap')assert.equal(placed,'heap','a heap context makes its site heap');
  if(placed==='frame')assert.equal(home,'frame','a frame placement has only frame contexts');
  if(placed!==home)assert.ok(deciding!==null||placedReason==='producer_unproved','a context placed apart from its own home names the deciding context');
  const today=list(row.today).map(value=>{const variant=object(value);fields(variant,'function home');text(variant.function);return kind(variant.home,COMPARISON_WIRE_KINDS.today,'today home');});
  const unknown=optionalText(row.today_unknown);
  if(agreement==='unmapped')assert.ok(unknown!==null||today.length===0,'an unmapped context names why');
  else{
   assert.ok(unknown===null&&today.length>0,'a compared context was observed in every variant it reaches');
   const agrees=placed==='heap'?today.every(spelled=>spelled==='heap'||spelled==='host'):placed==='frame'?today.every(spelled=>spelled==='frame'):placed==='region'&&today.every(spelled=>spelled==='call-region');
   assert.ok(!agrees,'an agreeing context is listed as a difference');
   assert.equal(agreement,placed==='heap'?'conservative':'proved','agreement contradicts the homes it compares');
  }
  for(const obligation of list(witness.obligations))reason(obligation);
  const multiplicity=object(witness.multiplicity);fields(multiplicity,'kind limit witness');kind(multiplicity.kind,['one','bounded','unbounded'],'multiplicity');text(multiplicity.witness);
  text(witness.retention_frontier);
  const edge=object(witness.edge);fields(edge,'kind hold');const edgeKind=kind(edge.kind,COMPARISON_WIRE_KINDS.edge,'edge');
  if(edgeKind==='stored')hold(edge.hold);else assert.equal(edge.hold,null,'only a store names its hold');
  const root=object(witness.root);fields(root,'kind holder detail reason');const rootKind=kind(root.kind,COMPARISON_WIRE_KINDS.root,'root');
  assert.equal(root.holder!==null,rootKind==='scope'||rootKind==='joined','a root names its holder exactly when it is a scope');
  assert.equal(root.detail!==null,rootKind==='returned'||rootKind==='outside','a root names its detail exactly when it is returned or outside');
  if(rootKind==='unknown')reason(root.reason);else assert.equal(root.reason,null,'only an unknown root has a reason');
  for(const value of list(witness.holders))hold(value);
  for(const proof of list(witness.proofs))assert.ok(proofs.has(count(proof)),'a difference names an unpublished proof');
 }
 return value as Observation;
}

/** The kind of repetition a multiplicity witness names, part by part, with
 * blocks and contexts taken out: whether the allocation's own context or a
 * caller between it and its frontier repeats is kept, since a proof that
 * instances never overlap answers the first and not the second. */
export function mechanism(witness:string,context:string):string{
 const whose=(key:string)=>key===context?'its context':'a caller';
 const parts=witness.replace(/^.*?:%\d+: /,'').replace(/; older instance retained$/,'').split('; ').map(part=>{
  let match:RegExpMatchArray|null;
  if((match=part.match(/^producing block bb\d+ is cyclic \(or its CFG is unknown\) in (.*)$/)))return 'its producing block is cyclic';
  if((match=part.match(/^(.*) is a recursive, reentrant or merged activation$/)))return `${whose(match[1]!)} is a recursive, reentrant or merged activation`;
  if((match=part.match(/^(.*) is reached more than once in one activation of its caller$/)))return `${whose(match[1]!)} is reached more than once in one activation of its caller`;
  if(/^frontier .* is not an ancestor of .*$/.test(part))return 'its frontier is not an ancestor';
  return part.replace(/\bbb\d+\b/g,'bbN').replace(/%\d+/g,'%N');
 });
 return [...new Set(parts)].join('; ');
}

/** One cause: the agreement, today's homes and the site's placement with its
 * reason; the context's own home when the join placed it elsewhere; for
 * repetition the mechanism that repeats; for an unmapped context, why it was
 * not observed. */
export function causeOf(row:Difference):string{
 const today=[...new Set(row.today.map(variant=>variant.home))].sort().join('+')||'none';
 const spell=(home:string,reason:{kind:string}|null)=>home+(reason?`(${reason.kind})`:'');
 const parts=[row.agreement,`today=${today}`,`home=${spell(row.placement.home,row.placement.reason)}`];
 if(row.home!==row.placement.home)parts.push(`own=${spell(row.home,row.reason)}`);
 if(row.reason?.kind==='repeated_instances')parts.push(`repeats=${mechanism(row.witness.multiplicity.witness,row.context)}`);
 if(row.today_unknown!==null)parts.push(`unobserved=${row.today_unknown.replace(/ (?:at|for|from) .*$/,'').replace(/: .*$/,'')}`);
 return parts.join(' ');
}

export type Configuration={corpus:CorpusName;project:string;backend:string;provider:string;status:'compared'|'unavailable';contexts:number;agreeing:number;differences:number;failure:string;comparison_failure:string;complete_inputs:string;note:string};
export type LocatedStringStorage=StringStorage&{corpus:CorpusName;project:string;backend:string;provider:string};
export type Located=Difference&{corpus:CorpusName;project:string;backend:string;provider:string;proofs:Proof[]};

const cell=(value:unknown)=>String(value).replace(/[\t\n\r]/g,' ');
const tsv=(header:readonly string[],rows:readonly (readonly unknown[])[])=>[header,...rows].map(row=>row.map(cell).join('\t')).join('\n')+'\n';

/** The causes table: every cause, how often, where, and the first site. */
export function causesTable(rows:readonly Located[]):string{
 const groups=new Map<string,{contexts:number;sites:Set<string>;projects:Set<string>;corpora:Map<string,number>;preparations:Map<string,number>;example:Located}>();
 for(const row of rows){
  const cause=causeOf(row),group=groups.get(cause)??{contexts:0,sites:new Set(),projects:new Set(),corpora:new Map(),preparations:new Map(),example:row};
  group.contexts++;group.sites.add(JSON.stringify([row.corpus,row.project,row.id]));group.projects.add(`${row.corpus}/${row.project}`);
  group.corpora.set(row.corpus,(group.corpora.get(row.corpus)??0)+1);
  const preparation=`${row.backend}/${row.provider}`;group.preparations.set(preparation,(group.preparations.get(preparation)??0)+1);
  groups.set(cause,group);
 }
 const spread=(counts:Map<string,number>)=>[...counts].sort(([a],[b])=>a.localeCompare(b,'en')).map(([name,n])=>`${name}=${n}`).join(' ');
 const ordered=[...groups].sort(([a,x],[b,y])=>y.contexts-x.contexts||a.localeCompare(b,'en'));
 return tsv(['cause','contexts','sites','projects','corpora','preparations','example'],ordered.map(([cause,group])=>{
  const at=group.example;
  return [cause,group.contexts,group.sites.size,group.projects.size,spread(group.corpora),spread(group.preparations),`${at.corpus}/${at.project} ${at.backend}/${at.provider} ${at.id.function}:%${at.id.value}:${at.id.storage} in ${at.context}`];
 }));
}

/** What an obligation's detail says, with its sites, contexts and callees
 * taken out: the opaque helper or operation, the unsealed outcome's kind. */
export function detailClass(detail:string|null):string{
 if(detail===null)return '';
 const text=detail.replace(/^.*?:%\d+: /,'');
 let match:RegExpMatchArray|null;
 if(text.startsWith('no activation holds both '))return 'no activation holds both';
 if((match=text.match(/^(unsealed (?:call|dispatch body) outcome): (\w+)/)))return `${match[1]}: ${match[2]}`;
 if((match=text.match(/^unsealed body outcome: .*?(@raises)?$/)))return `unsealed body outcome${match[1]?' (raises)':''}`;
 if((match=text.match(/^(.*?) at \S+$/)))return match[1]!;
 // A context key alone (an outliving or returned bound) is its frame's name.
 if(/^[^ ]+:(?:entry|merged)\b/.test(text))return '';
 return text.replace(/"[^"]*"/g,'"…"').replace(/%\d+/g,'%N');
}

/** Every obligation of every difference, by today's homes, kind and the
 * class of its detail: each is a proof the stage-2 home still lacks. */
export function obligationsTable(rows:readonly Located[]):string{
 const groups=new Map<string,{contexts:number;primary:number;sites:Set<string>}>();
 for(const row of rows){
  const today=[...new Set(row.today.map(variant=>variant.home))].sort().join('+')||'none';
  const kinds=new Set<string>();
  for(const obligation of row.witness.obligations){
   const key=[today,obligation.kind,detailClass(obligation.detail)].join('\t');
   if(kinds.has(key))continue;kinds.add(key);
   const group=groups.get(key)??{contexts:0,primary:0,sites:new Set()};
   group.contexts++;group.sites.add(JSON.stringify([row.corpus,row.project,row.id]));
   if(row.reason&&row.reason.kind===obligation.kind&&detailClass(row.reason.detail)===detailClass(obligation.detail))group.primary++;
   groups.set(key,group);
  }
 }
 const ordered=[...groups].sort(([a,x],[b,y])=>y.contexts-x.contexts||a.localeCompare(b,'en'));
 return tsv(['today','obligation','detail','contexts','primary','sites'],ordered.map(([key,group])=>[...key.split('\t'),group.contexts,group.primary,group.sites.size]));
}

/** The proofs one difference rests on, from its own preparation's table. */
function closure(proofs:readonly Proof[],named:readonly number[]):Proof[]{
 const byId=new Map(proofs.map(proof=>[proof.id,proof])),seen=new Set<number>(),pending=[...named];
 for(let id=pending.pop();id!==undefined;id=pending.pop()){if(seen.has(id))continue;seen.add(id);pending.push(...byId.get(id)!.causes);}
 return [...seen].sort((a,b)=>a-b).map(id=>byId.get(id)!);
}

export function locate(corpus:CorpusName,project:string,preparation:Preparation,observation:Observation):{configuration:Configuration;rows:Located[];stringStorage:LocatedStringStorage[]}{
 const comparison=observation.comparison;
 return {
  configuration:{corpus,project,...preparation,status:'compared',contexts:comparison.contexts,agreeing:comparison.agreeing,differences:comparison.differences.length,
   failure:comparison.failure?.kind??'',comparison_failure:comparison.comparison_failure??'',complete_inputs:String(comparison.complete_inputs),note:''},
  stringStorage:comparison.string_storage.map(witness=>({corpus,project,...preparation,...witness})),
  rows:comparison.differences.map(row=>({corpus,project,...preparation,...row,proofs:closure(comparison.proofs,row.witness.proofs)})),
 };
}

type Job={corpus:typeof CORPORA[number];project:string;preparation:Preparation};

/** The compiler's own words for a preparation it could not compare: the
 * last diagnostic line, never an empty cell. */
function unavailable(job:Job,status:number|null,signal:string|null,stderr:string):Configuration{
 const lines=stderr.split('\n').map(line=>line.trim()).filter(Boolean);
 return {corpus:job.corpus.name,project:job.project,...job.preparation,status:'unavailable',contexts:0,agreeing:0,differences:0,failure:'',comparison_failure:'',complete_inputs:'',
  note:`${signal?`signal ${signal}`:`exit ${status}`}: ${lines.slice(-3).join(' | ')||'no diagnostic'}`};
}

export async function compareCorpus(options:{root:string;binary:string;environment:NodeJS.ProcessEnv;out:string;jobs:number;corpora:readonly CorpusName[];only:readonly string[];say:(line:string)=>void}):Promise<{configurations:Configuration[];rows:Located[];stringStorage:LocatedStringStorage[]}>{
 const {root,binary,out,say}=options;
 const scratch=mkdtempSync(join(out,'configs-'));
 const jobs:Job[]=[];
 for(const corpus of CORPORA){
  if(!options.corpora.includes(corpus.name))continue;
  const directory=join(root,corpus.directory);
  for(const project of readdirSync(directory,{withFileTypes:true}).filter(entry=>entry.isDirectory()).map(entry=>entry.name).sort()){
   if(options.only.length&&!options.only.includes(project))continue;
   for(const preparation of PREPARATIONS)jobs.push({corpus,project,preparation});
  }
 }
 assert.ok(jobs.length>0,'placement comparison selected no project');
 const configurations:Configuration[]=new Array(jobs.length),located:Located[][]=new Array(jobs.length);
 const storageProofs:LocatedStringStorage[][]=new Array(jobs.length);
 // One project file per benchmark, written once: rewriting it while another
 // preparation of the same project reads it fails that preparation.
 const projects=new Map<string,string>();
 const configFor=(job:Job,path:string)=>{
  if(job.corpus.name!=='benchmarks')return join(root,path,'tsconfig.json');
  let config=projects.get(path);
  if(config===undefined){config=projectFor(root,path,scratch);projects.set(path,config);}
  return config;
 };
 let next=0,done=0;
 const worker=async()=>{
  for(let at=next++;at<jobs.length;at=next++){
   const job=jobs[at]!,path=`${job.corpus.directory}/${job.project}`;
   const config=configFor(job,path);
   const args=['regions',config,'--compare','--backend',job.preparation.backend,...(job.preparation.provider==='rc'?['--rc']:[]),...job.corpus.flags,'--no-acquire','--checkers','1'];
   const result=await activeCommand(binary,args,{cwd:root,env:options.environment});
   if(result.status===0){
    let observation:Observation;
    try{observation=validateComparison(JSON.parse(result.stdout),job.preparation);}
    catch(error){throw new Error(`placement comparison INSTRUMENT FAILURE: ${path} ${job.preparation.backend}/${job.preparation.provider}: ${(error as Error).message}`);}
    const placed=locate(job.corpus.name,job.project,job.preparation,observation);configurations[at]=placed.configuration;located[at]=placed.rows;storageProofs[at]=placed.stringStorage;
   }else{configurations[at]=unavailable(job,result.status,result.signal,result.stderr);located[at]=[];storageProofs[at]=[];}
   if(++done%200===0)say(`compared ${done} of ${jobs.length} preparations`);
  }
 };
 try{await Promise.all(Array.from({length:Math.min(options.jobs,jobs.length)},worker));}
 finally{rmSync(scratch,{recursive:true,force:true});}
 return {configurations,rows:located.flat(),stringStorage:storageProofs.flat()};
}

const sha=(bytes:string|Uint8Array)=>createHash('sha256').update(bytes).digest('hex');

export function writeReport(out:string,binary:string,configurations:readonly Configuration[],rows:readonly Located[],stringStorage:readonly LocatedStringStorage[]):Record<string,unknown>{
 const header=['corpus','project','backend','provider','status','contexts','agreeing','differences','failure','comparison_failure','complete_inputs','note'] as const;
 const files:Record<string,string|Uint8Array>={
  'configurations.tsv':tsv(header,configurations.map(row=>header.map(name=>row[name]))),
  'differences.jsonl.gz':gzipSync(rows.map(row=>JSON.stringify(row)).join('\n')+(rows.length?'\n':'')),
  'causes.tsv':causesTable(rows),
  'obligations.tsv':obligationsTable(rows),
  'string-storage.tsv':tsv(['corpus','project','backend','provider','function','value','context_id','context','utf16_units'],
   stringStorage.map(row=>[row.corpus,row.project,row.backend,row.provider,row.id.function,row.id.value,row.context_id,row.context,row.units])),
 };
 const pin=provenanceOf(binary);
 const summary={
  version:COMPARISON_VERSION,compiler:binary,compiler_sha256:sha(readFileSync(binary)),compiler_commit:pin?.sha??null,compiler_clean:pin?.clean??null,
  preparations:configurations.length,compared:configurations.filter(row=>row.status==='compared').length,
  unavailable:configurations.filter(row=>row.status==='unavailable').length,
  contexts:configurations.reduce((sum,row)=>sum+row.contexts,0),agreeing:configurations.reduce((sum,row)=>sum+row.agreeing,0),differences:rows.length,
  string_storage_proofs:Object.fromEntries(PREPARATIONS.map(({backend,provider})=>[
   `${backend}/${provider}`,stringStorage.filter(row=>row.backend===backend&&row.provider===provider).length,
  ])),
  analysis_failures:configurations.filter(row=>row.failure!=='').length,comparison_failures:configurations.filter(row=>row.comparison_failure!=='').length,
  causes:causesTable(rows).trimEnd().split('\n').length-1,
  files:Object.fromEntries(Object.entries(files).map(([name,bytes])=>[name,sha(bytes)])),
 };
 for(const [name,bytes]of Object.entries(files))writeFileSync(join(out,name),bytes);
 writeFileSync(join(out,'summary.json'),JSON.stringify(summary,null,1)+'\n');
 return summary;
}

const USAGE='usage: memory-comparison.ts --out <dir> [--jobs <n>] [--corpus memory,programs,benchmarks] [<project> ...]';
export function parseArguments(args:readonly string[]):{out:string;jobs:number;corpora:CorpusName[];only:string[]}{
 let out:string|undefined,jobs=8,corpora:CorpusName[]=CORPORA.map(corpus=>corpus.name);const only:string[]=[];
 for(let at=0;at<args.length;at++){
  const arg=args[at]!,value=()=>{const next=args[++at];assert.ok(next!==undefined,USAGE);return next;};
  if(arg==='--out')out=value();
  else if(arg==='--jobs'){jobs=Number(value());assert.ok(Number.isSafeInteger(jobs)&&jobs>0,USAGE);}
  else if(arg==='--corpus'){corpora=value().split(',') as CorpusName[];for(const name of corpora)assert.ok(CORPORA.some(corpus=>corpus.name===name),`unknown corpus: ${name}`);}
  else{assert.ok(!arg.startsWith('-'),USAGE);only.push(arg);}
 }
 assert.ok(out,USAGE);
 return {out,jobs,corpora,only};
}

runAsCommand(import.meta.url,async()=>{
 const root=resolve(ROOT),options=parseArguments(process.argv.slice(2)),binary=resolve(process.env.NTS_BIN??join(root,'target/release/nts'));
 assert.ok(existsSync(binary),`no compiler at ${binary}; set NTS_BIN`);
 mkdirSync(options.out,{recursive:true});
 const {configurations,rows,stringStorage}=await compareCorpus({root,binary,environment:process.env,...options,say:console.log});
 const summary=writeReport(options.out,binary,configurations,rows,stringStorage);
 console.log(JSON.stringify(summary,null,1));
});
