// Explicit post-run analysis. It reports potential dependencies of attempts;
// no current source observation is a historical syscall return value.
import {basename,dirname,isAbsolute,relative,resolve,sep} from 'node:path';
import {OracleFilesystem,type InputIdentity} from '../differential/oracle-filesystem.ts';
import type {HostObservation} from '../differential/oracle-runtime.ts';
import type {InputSnapshot} from './module-closure.ts';
import type {FileObserverReceipt} from './file-input-observer.ts';
import {deriveInputTrace,type InputIndexEnd,type InputIndexExecution,type InputIndexExecRequest,type InputIndexRow,type InputSubject,type InputTraceDerivation,type RuntimeObservation} from './rust-test-inputs.ts';
import {runtimeInputRequirement,type InputRequirement} from './rust-input-operations.ts';
import {compileRuntimeRepositoryClaims,type RuntimeClaimAnswer} from './rust-input-claims.ts';
import {durableRecordStream} from './durable-record.ts';
import {byteFactText,LEGACY_OBSERVATION_ROW_BYTES,type ByteFact} from './file-input-observer.ts';
import {validateReaderSourceObservations} from './reader-observations.ts';
import type {RustRuntimeTarget} from './rust-runtime-declarations.ts';
import {runtimeSourceAnchor} from './rust-source-anchor.ts';
import {finishedFrom,readPreparedRustTestExecution,readRustTestExecution,rustTestExecutionClassifier} from './rust-test-execution.ts';
import type {CaptureArtifact,FollowedCapture} from './file-input-observer.ts';
import {rustInputReportPool} from './rust-input-report.ts';
import {readRustBuildProvenance,runtimeProvenanceClassifier,runtimeInstalledInputClassifier} from './rust-input-provenance.ts';
import type {CapturedBoundaryFactory} from './captured-path.ts';

/** One traced process tree's raw capture, with what binds it: its Cargo target
 * or the doctest calls Cargo's capture holds, and the observer receipt. A
 * legacy null receipt confers no ABI interpretation authority. */
export type RustInputCapture=Omit<InputTraceDerivation,'observer'>&{observer:FileObserverReceipt|null};

export type RuntimeSubjectAssessment={subject:InputSubject;requirement:InputRequirement;outcome:'unknown';
  state:'claimed'|'uncovered'|'literal';spelling?:string;identity?:InputIdentity;endpoint?:RuntimeClaimAnswer;
  identityBasis:'current-source'|'capture-components'|'capture-descriptor';components:{observation:HostObservation;answer:RuntimeClaimAnswer}[];reason?:string};
const inside=(root:string,path:string)=>{const part=relative(root,path);return part!=='..'&&!part.startsWith('..'+sep)&&!isAbsolute(part);};

/** Scope is a report of current component identity, never an exemption or a
 * syscall outcome. An unresolved spelling cannot certify an external input. */
export function runtimeAssessmentScope(root:string,assessment:RuntimeSubjectAssessment){
  const components=assessment.components.map((row,index)=>({index,scope:inside(root,row.observation.path)?'repository' as const:'external' as const,
    path:row.observation.path,state:row.answer.kind}));
  const identity=assessment.identity,exact=identity&&(identity.state==='resolved'||identity.path===identity.component);
  const endpoint=exact?{scope:inside(root,identity.path)?'repository' as const:'external' as const,path:identity.path,
    state:assessment.endpoint?.kind??'uncovered' as const}:undefined;
  return {scope:assessment.state==='literal'?'literal' as const:endpoint?.scope??'unresolved' as const,
    ...(endpoint?{endpoint}:{}),components,
    repositoryEndpointGaps:endpoint?.scope==='repository'&&endpoint.state!=='claimed'?1:0,
    repositoryComponentGaps:components.filter(row=>row.scope==='repository'&&row.state!=='claimed').length,
    externalEndpointGaps:endpoint?.scope==='external'&&endpoint.state!=='claimed'?1:0,
    externalComponentGaps:components.filter(row=>row.scope==='external'&&row.state!=='claimed').length};
}

/** An endpoint claim alone never covers a path through undeclared aliases.
 * Resolve raw component order first, then check every recorded component's
 * own required role. Outside components remain explicit gaps for a separately
 * bound external protocol; an outside spelling cannot bypass source claims. */
type RuntimeSubjectValidator=ReturnType<typeof runtimeSubjectValidator>;
export function runtimeSubjectValidator(root:string,snapshot:InputSnapshot,options:{capturedIdentities?:boolean;memoizeClaims?:boolean}={}){
  const claims=compileRuntimeRepositoryClaims(root,snapshot,{memoize:options.memoizeClaims??true}),anchor=runtimeSourceAnchor(root);
  return {matchingStatistics:claims.statistics,assess(row:RuntimeObservation,subject:InputSubject,observer:FileObserverReceipt|null):RuntimeSubjectAssessment{
    const requirement=runtimeInputRequirement(row,subject,observer),components:RuntimeSubjectAssessment['components']=[];
    const captured=options.capturedIdentities||subject.kind==='path'&&subject.resolution!==undefined;
    const identityBasis:RuntimeSubjectAssessment['identityBasis']=captured?(subject.kind==='descriptor'?'capture-descriptor':'capture-components'):'current-source';
    const base={subject:structuredClone(subject),requirement,outcome:'unknown' as const,identityBasis,components};
    if(requirement.kind==='literal')return {...base,state:'literal'};
    if(requirement.kind==='unknown')return {...base,state:'uncovered',reason:requirement.reason};
    return anchor.fence(()=>{
    const spelling=subject.kind==='descriptor'?subject.target:subject.anchor.kind==='absolute'?subject.name:subject.anchor.path+'/'+subject.name;
    if(captured){
      let identity:InputIdentity;
      if(subject.kind==='descriptor')identity={state:'resolved',path:subject.target};
      else{
        const proof=subject.resolution;
        if(!proof||proof.state==='unavailable')return {...base,state:'uncovered',spelling,reason:'capture-time pathname identity unavailable'+(proof?': '+proof.error:'')};
        if(proof.finalLink&&requirement.following==='no-follow')return {...base,state:'uncovered',spelling,reason:'capture-time final no-follow link identity was not retained'};
        for(const part of proof.components){
          const observations:HostObservation[]=[{kind:'runtimeKind',path:part.path,value:part.kind==='missing'?null:part.kind}];
          if(part.kind==='symlink'&&part.link!==undefined)observations.push({kind:'readlink',path:part.path,value:part.link});
          for(const observation of observations)components.push({observation,answer:inside(root,observation.path)?claims.matchComponent(observation):anchor.component(observation)});
        }
        const final=proof.components.at(-1);
        identity=proof.state==='resolved'?{state:'resolved',path:proof.path}:{state:proof.state,path:proof.finalComponent===true?proof.path:spelling,component:proof.path,kind:final?.kind==='missing'?null:final?.kind??null};
      }
      const endpoint=claims.match(requirement,identity),complete=endpoint.kind==='claimed'&&components.every(row=>row.answer.kind==='claimed');
      return {...base,state:complete?'claimed':'uncovered',spelling,identity,endpoint};
    }
    const facts:HostObservation[]=[],filesystem=new OracleFilesystem(fact=>{facts.push(fact);});
    const recordComponents=()=>{for(const observation of facts){
      const answer=inside(root,observation.path)?claims.matchComponent(observation):anchor.component(observation);
      components.push({observation:structuredClone(observation),answer});
    }};
    let identity:InputIdentity;
    try{identity=filesystem.inputIdentity(spelling,root,subject.kind!=='descriptor'&&requirement.following!=='no-follow',fact=>{facts.push(fact);});}
    catch(error){recordComponents();return {...base,state:'uncovered',spelling,reason:'source identity unresolved: '+String(error)};}
    recordComponents();
    const endpoint=claims.match(requirement,identity),complete=endpoint.kind==='claimed'&&components.every(row=>row.answer.kind==='claimed');
    return {...base,state:complete?'claimed':'uncovered',spelling,identity,endpoint};
    });
  }};
}

export type RuntimeTargetInputs={target:RustRuntimeTarget;snapshot:InputSnapshot};

export type RuntimeProbe={owner:'gnu-linker-library-option';
  path:string;executable:string;argument:string;absent:boolean};
type ProbeRequest=Omit<InputIndexExecRequest,'entry'>&{entry:Pick<InputIndexExecRequest['entry'],'target'|'argv'>};
const taskIdentity=(pid:number,birth:string)=>pid+':'+birth;

function requestArguments(request:ProbeRequest){
  const {argv}=request.entry;
  if(request.canceled||argv.error||argv.truncated||argv.null)return;
  let text:string;
  try{text=byteFactText(argv,'toolchain probe arguments');}catch{return;}
  if(!text.endsWith('\0'))return;
  return {attempt:request.attempt,args:text.slice(0,-1).split('\0')};
}

function invokedArguments(image:InputIndexExecution,requests:ReadonlyMap<string,ProbeRequest>){
  const loader=image.imageLoader;
  const attempt=image.argvSource?.kind==='request'&&image.argvSource.state==='observed'?image.argvSource.attempt:
    loader?.namespaceStable&&loader.capture.state==='captured'?loader.capture.request:undefined;
  const request=attempt?requests.get(attempt):undefined;
  return request?.pid===image.pid&&request.birth===image.birth?requestArguments(request):undefined;
}

/** These lookups are derived from the exact invocation and observed pathname.
 * A matching present path still needs its own canonical claim. */
function linkerProbes(root:string,requests:ReadonlyMap<string,ProbeRequest>,recent:ReadonlyMap<string,string>){
  const invocations=new Map<number,ReturnType<typeof invokedArguments>>();
  const invoked=(image:InputIndexExecution)=>{
    if(!invocations.has(image.id))invocations.set(image.id,invokedArguments(image,requests));
    return invocations.get(image.id);
  };
  return (row:RuntimeObservation,image:InputIndexExecution,assessment:RuntimeSubjectAssessment):RuntimeProbe|undefined=>{
    const {subject,identity,spelling,requirement}=assessment;
    const tool=basename(image.path);
    if(requirement.kind!=='readlink'||(tool!=='ld'&&tool!=='ld.bfd')||inside(root,image.path)||
      row.canceled||row.attempt.tgid!==image.pid||row.attempt.birth!==image.birth||subject.kind!=='path'||!spelling||!identity||
      identity.state==='not-directory'||identity.state==='missing'&&identity.component!==identity.path)return;
    const {path}=identity;
    const resolution=subject.resolution;
    if(!inside(root,path)||resolve(spelling)!==path||resolution?.state==='unavailable'||resolution?.components.some(part=>part.kind==='symlink'))return;
    const candidate=basename(path);
    if(dirname(path)!==row.cwd||!candidate.startsWith('-l')||candidate.length<=2)return;
    const invocation=invoked(image),latest=recent.get(taskIdentity(image.pid,image.birth));
    if(!invocation||invocation.attempt!==latest)return;
    const argument=invocation.args.slice(1).find(arg=>arg===candidate||arg==='-plugin-opt=-pass-through='+candidate);
    if(!argument)return;
    return {owner:'gnu-linker-library-option',path,argument,executable:image.path,absent:identity.state==='missing'};
  };
}

/** Diagnostics of captured facts only. Continuing in the request's image
 * proves neither a failed exec nor a successful same-path re-exec. */
function runtimeExecutionDiagnostics(){
  const vector=()=>({present:0,missing:0,truncated:0,unreadable:0,null:0,maxBytes:0});
  const argv=vector(),environment=vector(),requests=new Map<string,{image:number;canceled:boolean;bound:boolean;continued:boolean}>();
  const pending=new Map<string,string>(),task=(pid:number,birth:string)=>pid+':'+birth;
  const count=(counts:ReturnType<typeof vector>,fact:ByteFact|undefined)=>{
    if(!fact){counts.missing++;return;}counts.present++;counts.maxBytes=Math.max(counts.maxBytes,fact.hex.length/2);
    if(fact.truncated)counts.truncated++;if(fact.error)counts.unreadable++;if(fact.null)counts.null++;
  };
  return {observe(row:InputIndexRow){
    if(row.kind==='exec-request'){
      count(argv,row.entry.argv);count(environment,row.entry.environment);
      requests.set(row.attempt,{image:row.image,canceled:row.canceled,bound:false,continued:false});
      const key=task(row.pid,row.birth);pending.delete(key);if(!row.canceled)pending.set(key,row.attempt);
    }else if(row.kind==='execution'&&row.argvSource?.kind==='request'){
      const request=requests.get(row.argvSource.attempt);if(request)request.bound=true;
    }else if(row.kind==='observation'){
      const attempt=pending.get(task(row.attempt.tgid,row.attempt.birth)),request=attempt?requests.get(attempt):undefined;
      if(request&&row.attempt.id!==attempt&&row.image===request.image)request.continued=true;
    }
  },summary(){
    const rows=[...requests.values()],bound=rows.filter(row=>row.bound).length,unbound=rows.filter(row=>!row.bound);
    return {requests:rows.length,bound,unbound:unbound.length,canceled:rows.filter(row=>row.canceled).length,
      unboundContinuedSameImage:unbound.filter(row=>row.continued).length,unboundWithoutObservedContinuation:unbound.filter(row=>!row.continued).length,
      argv:{...argv},environment:{...environment}};
  }};
}
type Receipt=CaptureArtifact&{path:string};
/** One pass over the raw capture, the authority, derives the attributed rows
 * this validates as they arrive. The report is published atomically only once
 * the raw's terminal drain and completion are checked. Product status and
 * setup work remain separate from runtime coverage.
 *
 * A test binary's capture is bound from its start to the receipt its replay
 * published before it ran (`prepared`), and at its end to its replay's
 * finished receipt (`execution`), which must be that prepared receipt's
 * (finishedFrom). Given `closed` instead of `execution`, the capture is read
 * while its observer still writes it; `closed` settles with the finished
 * receipt once its binary has closed, or with null when the replay was
 * abandoned, which fails the validation; `consumed` hears each read of it
 * (file-input-observer.ts's FollowedCapture). Either way the report is the same,
 * byte for byte: nothing it holds depends on when the capture was read. A
 * capture with no prepared receipt (one traced before they existed) is bound
 * to its finished receipt throughout. */
export async function validateRustInputCapture(options:{capture:RustInputCapture;output:string;targets:ReadonlyMap<string,RuntimeTargetInputs>;
  prepared?:Receipt;execution?:Receipt;closed?:Promise<Receipt|null>;consumed?:FollowedCapture['consumed'];build?:Receipt;memoizeClaims?:boolean;provenanceBoundary?:CapturedBoundaryFactory}){
  const {capture}=options,validators=new Map<string,RuntimeSubjectValidator>(),installed=new Map<string,ReturnType<typeof runtimeInstalledInputClassifier>>();
  if(options.closed&&(options.execution||!options.prepared))throw Error('Rust input validation: a capture read as it is written is bound to its prepared receipt alone');
  const executions=runtimeExecutionDiagnostics();
  const executionRequests:ProbeRequest[]=[],requestsByAttempt=new Map<string,ProbeRequest>(),recentRequests=new Map<string,string>();
  const prepared=options.prepared?readPreparedRustTestExecution(options.prepared):undefined;
  const finished=options.execution?readRustTestExecution(options.execution):undefined;
  if(prepared&&finished)finishedFrom(prepared,finished);
  // What the replay was bound to when it ran: its prepared receipt, else its finished one.
  const context=prepared??finished,images=new Map<number,InputIndexExecution>();
  // A replay's classifier needs its root, which its capture names first.
  let classifier=context?undefined:rustTestExecutionClassifier(undefined,capture.root),root:number|undefined;
  const buildReference=options.build??(context?.cargo.path?{...context.cargo,path:context.cargo.path}:undefined);
  const build=buildReference?readRustBuildProvenance(buildReference):{artifacts:[],outputDirectories:[]};
  const probeOf=linkerProbes(capture.root,requestsByAttempt,recentRequests);
  if(context?.provenance&&context.provenance.sourceRoot!==capture.root)throw Error('Rust input validation: capture provenance has a different source root');
  const provenance=runtimeProvenanceClassifier({sourceRoot:capture.root,...build,roots:context?.provenance?.roots??[],...(context?.provenance?{window:context.provenance.window}:{})},{boundary:options.provenanceBoundary});
  if(context&&buildReference&&(buildReference.sha256!==context.cargo.sha256||buildReference.bytes!==context.cargo.bytes))
    throw Error('Rust input validation: Cargo provenance differs from replay receipt');
  if(context&&JSON.stringify(context.target)!==JSON.stringify(capture.target))throw Error('Rust input validation: replay receipt has a different Cargo target');
  const counts={runtimeAttempts:0,subjects:0,reportedSubjects:0,claimed:0,literals:0,gaps:0,probes:0,setupAttempts:0,terminalFacts:0,
    emittedExecutables:0,loaderProbes:0,ownedOutputs:0,buildArtifacts:0,buildScriptOutputs:0,hostEnvironment:0,buildNamespace:0,installedDependencies:0,
    repositorySubjects:0,externalSubjects:0,unresolvedSubjects:0,repositoryEndpointGaps:0,repositoryComponentGaps:0,externalEndpointGaps:0,externalComponentGaps:0};
  const unresolvedByKind:Record<string,number>={};
  const repositoryCoverage=()=>counts.repositoryEndpointGaps||counts.repositoryComponentGaps?'incomplete' as const:
    counts.unresolvedSubjects||counts.probes?'unresolved' as const:'complete' as const;
  let complete:InputIndexEnd|undefined;
  await durableRecordStream(options.output,async append=>{
    let batch:string[]=[],size=0;
    const flush=async()=>{if(size){const text=batch.join('');batch=[];size=0;await append(text);}};
    // Rows wait in the batch until it fills: only a flush is asynchronous.
    const emit=(value:unknown):void|Promise<void>=>{
      const line=JSON.stringify(value)+'\n',bytes=Buffer.byteLength(line);
      if(bytes>LEGACY_OBSERVATION_ROW_BYTES)throw Error('Rust input validation: report row exceeds bounded row size');
      batch.push(line);size+=bytes;if(size>=64*1024)return flush();
    };
    const pool=rustInputReportPool(emit);
    await emit({kind:'validation-start',version:8,retention:'uncovered-and-probes',raw:capture.raw,sourceRoot:capture.root,outcomes:'unknown',identityBasis:'capture-identity-or-labelled-history',
      provenance:{build:buildReference??null,prepared:options.prepared??null}});
    const {observer,...derivation}=capture;
    const opened=async(source:string,inputs:RuntimeTargetInputs):Promise<RuntimeSubjectValidator>=>{
      validateReaderSourceObservations(inputs.snapshot,capture.root);
      for(const fact of inputs.snapshot.observations)if(fact.environment)
        await emit({kind:'project-host-observation',source,observation:fact.observation,environment:fact.environment,scope:'host-environment'});
      for(const fact of inputs.snapshot.observations)if(fact.dependency)
        await emit({kind:'project-installed-observation',source,observation:fact.observation,dependency:fact.dependency,scope:'installed-dependency'});
      const validator=runtimeSubjectValidator(capture.root,inputs.snapshot,{capturedIdentities:context?.version===2||build.buildNamespace!==undefined,memoizeClaims:options.memoizeClaims??true});validators.set(source,validator);
      installed.set(source,runtimeInstalledInputClassifier(capture.root,inputs.snapshot));
      return validator;
    };
    // An attempt whose subjects are all discharged is decided synchronously;
    // only one that leaves report rows awaits their interning and writing.
    const runtime=(row:RuntimeObservation,source:string,validator:RuntimeSubjectValidator):void|Promise<void>=>{
      counts.runtimeAttempts++;counts.probes+=row.probes.length;
      if(!classifier)throw Error('Rust input validation: an attempt precedes its capture\'s root');
      const image=images.get(row.image);if(image)classifier.observe(row,image);
      const reported:{assessment:RuntimeSubjectAssessment;scope:ReturnType<typeof runtimeAssessmentScope>;processProbe:ReturnType<typeof probeOf>}[]=[];
      for(const subject of row.subjects){
        counts.subjects++;
        const requirement=runtimeInputRequirement(row,subject,capture.observer);
        const known=provenance.classify(subject,requirement)??installed.get(source)?.classify(subject,requirement);
        if(known){
          if(known.kind==='owned-output')counts.ownedOutputs++;
          else if(known.kind==='cargo-artifact')counts.buildArtifacts++;
          else if(known.kind==='build-script-output')counts.buildScriptOutputs++;
          else if(known.kind==='build-namespace')counts.buildNamespace++;
          else if(known.kind==='installed-dependency')counts.installedDependencies++;
          else counts.hostEnvironment++;
          if(inside(capture.root,known.path))counts.repositorySubjects++;else counts.externalSubjects++;
          continue;
        }
        const assessment=validator.assess(row,subject,capture.observer);
        const classification=image?classifier.classify(row,image,assessment):undefined;
        if(classification?.kind==='emitted-executable')counts.emittedExecutables++;
        else if(classification?.kind==='loader-probe')counts.loaderProbes++;
        else if(assessment.state==='claimed')counts.claimed++;else if(assessment.state==='literal')counts.literals++;else counts.gaps++;
        const scope=runtimeAssessmentScope(capture.root,assessment);
        if(scope.scope==='repository')counts.repositorySubjects++;else if(scope.scope==='external')counts.externalSubjects++;
        else if(scope.scope==='unresolved'&&!classification)counts.unresolvedSubjects++;
        if(!classification){
          counts.repositoryEndpointGaps+=scope.repositoryEndpointGaps;counts.repositoryComponentGaps+=scope.repositoryComponentGaps;
          counts.externalEndpointGaps+=scope.externalEndpointGaps;counts.externalComponentGaps+=scope.externalComponentGaps;
        }
        // The raw capture retains every attempt. The decision
        // report counts discharged subjects and keeps full evidence only
        // where a declaration or provenance obligation remains unresolved.
        if(!classification&&assessment.state==='uncovered'){
          counts.reportedSubjects++;
          const key=assessment.requirement.kind+':'+row.syscall;unresolvedByKind[key]=(unresolvedByKind[key]??0)+1;
          reported.push({assessment,scope,processProbe:image?probeOf(row,image,assessment):undefined});
        }
      }
      if(!reported.length&&!row.probes.length)return;
      return (async()=>{
        for(const {assessment,scope,processProbe} of reported)
          await emit({kind:'runtime-subject',source,phase:row.phase,attempt:row.attempt,image:row.image,syscall:row.syscall,args:row.args,
            ...(processProbe?{processProbe}:{}),...await pool.subject({...assessment,scope})});
        if(row.probes.length)await emit({kind:'runtime-probes',source,phase:row.phase,attempt:row.attempt,probes:row.probes,outcome:'unknown'});
      })();
    };
    const closed=options.closed;
    await deriveInputTrace({...derivation,...(observer?{observer}:{}),...(closed?{closed,...(options.consumed?{consumed:options.consumed}:{})}:{})},row=>{
      if(row.kind==='index-complete'){complete=row;return;}
      if(row.kind==='root'){
        if(root!==undefined)throw Error('Rust input validation: a capture names two roots');
        root=row.pid;if(context)classifier=rustTestExecutionClassifier({...context,pid:root},capture.root);
        return;
      }
      executions.observe(row);
      if(row.kind==='exec-request'){
        // Only a request's target and argv are read later: its environment,
        // most of a request's bytes, is never kept past this row.
        const {entry,...request}=row,retained:ProbeRequest={...request,entry:{target:{...entry.target},argv:{...entry.argv}}};
        executionRequests.push(retained);requestsByAttempt.set(row.attempt,retained);
        if(!row.canceled)recentRequests.set(taskIdentity(row.pid,row.birth),row.attempt);
        return;
      }
      if(row.kind==='execution'){images.set(row.id,row);return;}
      if(row.kind==='terminal-fact'){counts.terminalFacts++;return;}
      if(row.kind!=='observation')return;
      if(row.phase!=='test-runtime'&&row.phase!=='doctest-runtime'){
        counts.setupAttempts++;return;
      }
      const source=row.source,inputs=source?options.targets.get(source):undefined;
      if(!source||!inputs||inputs.target.source!==source)throw Error('Rust input validation: runtime source has no Cargo declaration: '+String(source));
      if(row.phase==='test-runtime'&&!inputs.target.unitTests||row.phase==='doctest-runtime'&&!inputs.target.doctests)
        throw Error('Rust input validation: target does not own '+row.phase+': '+source);
      if(row.phase==='test-runtime'&&(!capture.target||capture.target.source!==source||capture.target.name!==inputs.target.name
        ||JSON.stringify([...capture.target.kind].sort())!==JSON.stringify([...inputs.target.kind].sort())))
        throw Error('Rust input validation: Cargo artifact target mismatch: '+source);
      const validator=validators.get(source);
      return validator?runtime(row,source,validator):opened(source,inputs).then(opened=>runtime(row,source,opened));
    });
    if(!complete)throw Error('Rust input validation: raw derivation did not complete');
    let reference=options.execution,execution=finished;
    if(closed){
      reference=await closed??undefined;
      if(!reference)throw Error('Rust input validation: its replay was abandoned before its receipt');
      execution=readRustTestExecution(reference);finishedFrom(prepared!,execution);
    }
    if(execution&&(complete.raw.path!==execution.raw.path||complete.raw.sha256!==execution.raw.sha256
      ||complete.raw.bytes!==execution.raw.bytes||complete.terminal.root!==execution.pid||root!==execution.pid))
      throw Error('Rust input validation: replay receipt differs from its raw capture');
    await emit({kind:'validation-complete',version:8,complete:true,coverage:counts.gaps||counts.probes?'incomplete':'complete',repositoryCoverage:repositoryCoverage(),counts,unresolvedByKind,
      raw:complete.raw,terminal:complete.terminal,execution:reference??null});
    await flush();
  },{gzip:true});
  return {counts,unresolvedByKind,coverage:counts.gaps||counts.probes?'incomplete' as const:'complete' as const,repositoryCoverage:repositoryCoverage(),
    executions:executions.summary(),
    executionFacts:{images:[...images.values()],requests:executionRequests},
    matching:[...validators].map(([source,validator])=>({source,...validator.matchingStatistics()}))};
}
