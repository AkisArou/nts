import {gitArguments} from "./git-arguments/main.ts";
import {registerCommandCloser,runAsCommand} from "../differential/command-entry/main.ts";
import {readProcessStat} from "../differential/process-stat/main.ts";
// Evaluate each endpoint's own rules and derived inputs in immutable trees.
// The caller's working files and the other endpoint cannot narrow that view.
import { createHash } from "node:crypto";
import { registerHooks } from "node:module";
import {infrastructureProbe,type InfrastructureProbe,type ProbeRequest,type ProbeResult} from './infrastructure-probe.ts';
import {spawnSync} from "node:child_process";
import {activeCommand} from "./active-process.ts";
import {corpusProjectsFor,type CorpusProjects} from './corpus-region.ts';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, renameSync, rmdirSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import {basename,dirname,isAbsolute,join,relative,resolve} from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { unionChecks, type Checks } from "./checks.ts";
import {cargoWorkspace,resolveInCandidate,type AbsentFromCandidate} from "./candidate-workspace.ts";
import {committedChanges,type PathChange} from "./change-paths.ts";
import {linkTree} from "../inputs/linker.ts";
import {cargoConfigurationFailure,withCargoConfigurationSync} from './cargo.ts';
import {acceptedRustSelectorIdentity,acceptedRustSelectorSnapshot,type RustSelectorTrust} from "./rust-selector.ts";
import {selectorDependencyCatalog} from "./rust-selector-inputs.ts";
import {readRustRecordDecision,type RustRecordDecision,type RustRecordDecisionAtRevision} from './rust-selector-decision.ts';
import {installationCatalogTrust,installationCatalogPath,installationIdentityPath,installationPins} from '../inputs/dependency-inputs.ts';
import {readDependencyCatalogTrust,InvalidInstallationCatalog} from '../inputs/dependency-catalog.ts';

type Arm = { kind: string; asks: string; run: string; if?: string };
type Rule = { name: string; paths: string[]; steps: string[]; arms: Arm[]; full?: boolean; wide?: boolean; doctests?: string[]; tooling?: string[] | "all"; rust?: string[] | "all" };
export type StepSuccessors = Record<string, { steps: string[]; reason?: string }>;
/** `corpusProjects`: how this endpoint's graph read the corpus projects; an
 * endpoint whose rules predate the corpus region omits it. */
export type RuleView = { revision: string; checks: Checks; catalogue: string[]; successors?: StepSuccessors; rules: Rule[]; corpusProjects?: CorpusProjects; rustCompilePaths?: string[]; selector?: { identity: string | null; existing: RuleView; decision?:RustRecordDecision } };
/** `absent`: what the base's rules owe that the candidate's Cargo workspace no longer has, dropped from `checks` (candidate-workspace.ts). */
export type RangeSelection = { base: string; tip: string; checks: Checks; views: RuleView[]; absent?: AbsentFromCandidate; candidateNewPaths?: { identity: string; paths: string[] }; acceptedRustRecord?: {revision:string;blob:string}|null;rustRecords?:RustRecordDecisionAtRevision[] };
const SELF = fileURLToPath(import.meta.url);
const INFRASTRUCTURE_CODE = "NTS_SELECTION_INFRASTRUCTURE";
const INFRASTRUCTURE_EXIT = 75;
export class SelectionInfrastructureError extends Error {
  readonly code = INFRASTRUCTURE_CODE;
}
export function selectionInfrastructure(error:unknown):boolean {
  // Endpoint rules import this module from their own committed tree. Their
  // error class has a different module identity, so retain the explicit brand.
  return error instanceof SelectionInfrastructureError || cargoConfigurationFailure(error)
    || error instanceof Error && "code" in error && error.code === INFRASTRUCTURE_CODE
    || error instanceof AggregateError&&error.errors.some(selectionInfrastructure);
}
function infrastructure<T>(operation:string,run:()=>T):T {
  try{return run();}catch(error){throw new SelectionInfrastructureError(`INSTRUMENT ${operation}: ${String(error)}`,{cause:error});}
}

/** Probe failures are unavailable instruments; ordinary exits remain the
 * selector's answer to classify (including compare-and-delete races). */
export function selectorQuestion(command:string,args:readonly string[],options:Omit<ProbeRequest,'command'|'args'|'exits'>,probe:InfrastructureProbe=infrastructureProbe):string{
  let result;
  try{result=probe({...options,command,args,exits:'classify'});}
  catch(error){throw new SelectionInfrastructureError(`INSTRUMENT ${options.purpose}: ${String(error)}`,{cause:error});}
  return selectorOutput(options.purpose,result);
}

function selectorOutput(purpose:string,{status,stdout,stderr}:ProbeResult):string{
  if(status!==0)throw Object.assign(new Error(`${purpose} exited ${status}: ${(stderr??'').trim()}`),{status});
  return stdout;
}

function git(repo: string, ...args: string[]): string {
  return infrastructure(`selector git ${args[0]}`,()=>selectorQuestion("git",gitArguments(args),{purpose:`selector git ${args[0]}`,cwd:repo,stdio:["ignore","pipe","pipe"],maxBuffer:64<<20}).trim());
}

function processIdentity(pid:number):{start:string;live:boolean}|null {
  const stat=readProcessStat(pid);
  return stat?{start:String(stat.started),live:stat.live}:null;
}

/** A selector owner's boot, PID and process start. A terminated selector may
 * not reach finally; this identity, not age, proves its sources abandoned,
 * and a reused PID cannot keep them alive. Refs and folders share it. */
type OwnerIdentity={pid:number;start:string;boot:string};
function bootIdentity():string{
  const boot=readFileSync("/proc/sys/kernel/random/boot_id","utf8").trim().replaceAll("-","");
  if(!/^[a-f0-9]{32}$/.test(boot))throw new Error("invalid boot identity");
  return boot;
}
function ownIdentity(boot:string):OwnerIdentity{
  const identity=processIdentity(process.pid);
  if(!identity?.live)throw new Error("selector process identity is unavailable");
  return {pid:process.pid,start:identity.start,boot};
}
function ownerDead(owner:OwnerIdentity,boot:string):boolean{
  const identity=owner.boot===boot?processIdentity(owner.pid):null;
  return !identity?.live||identity.start!==owner.start;
}
const ownerLabel=(owner:OwnerIdentity)=>`${owner.pid}-${owner.start}-${owner.boot}`;
/** The identity a ref or folder name carries in its first three groups. */
function namedOwner(match:RegExpExecArray|null):OwnerIdentity|null{
  const [,pid,start,boot]=match??[];
  return pid&&start&&boot?{pid:Number(pid),start,boot}:null;
}

function collectPin(repo:string,ref:string,expected:string):void {
  try{git(repo,"update-ref","-d",ref,expected);}
  catch(error){
    // Another collector can remove this exact dead owner's ref after our
    // enumeration. Only an independently confirmed absence completes it;
    // a changed ref or any other Git failure remains infrastructure failure.
    try{selectorQuestion("git",gitArguments(["show-ref","--verify","--quiet",ref]),{purpose:`selector ref absence ${ref}`,cwd:repo,stdio:["ignore","pipe","pipe"]});}
    catch(probe){
      if(selectionInfrastructure(probe))throw probe;
      if((probe as {status?:number;signal?:string}).status===1&&!(probe as {signal?:string}).signal)return;
    }
    throw error;
  }
}

function selectorPins(repo:string,owner:OwnerIdentity,nonce:string):string {
  return infrastructure("selector object lifetime",()=>{
    for(const row of git(repo,"for-each-ref","--format=%(refname) %(objectname)","refs/nts-selector/").split("\n")){
      const [ref,expected]=row.split(" ");
      if(!ref||!expected)continue;
      const named=namedOwner(/^refs\/nts-selector\/(\d+)-(\d+)-([a-f0-9]{32})-[A-Za-z0-9-]+\/(?:base|tip)$/.exec(ref));
      if(named&&ownerDead(named,owner.boot))collectPin(repo,ref,expected);
    }
    return `refs/nts-selector/${ownerLabel(owner)}-${nonce}`;
  });
}

/** A source folder is named by its owner from birth (mkdtemp's suffix is its
 * nonce); a collector's claim carries the collector's own identity. Legacy
 * folders without an identity never match and are left for a person. */
const SOURCE_FOLDER=/^(?:range|collect)-(\d+)-(\d+)-([a-f0-9]{32})-[A-Za-z0-9]{6}$/;
/** Receipts a source owner records: tooling/inputs/dependency-inputs.ts's tree identity and catalog. */
const SOURCE_RECEIPT=/\/\.cache\/nts-dependencies\/[a-f0-9]{64}\/trees\/[a-f0-9]{64}(?:\.catalog)?\.json$/;
type SourceRecord={version:3;pid:number;start:string;boot:string;created:number;repo:string;registry:string;pins:string[];receipts:string[]};
function writeSourceRecord(directory:string,record:SourceRecord):void{
  // Renamed into place: a collector reads either the previous or the complete record.
  const file=join(directory,"owner.json"),partial=file+".partial";
  writeFileSync(partial,JSON.stringify(record)+"\n");renameSync(partial,file);
}
/** The receipts a dead owner's record lists. A record is written before any
 * receipt it lists exists, so one never written lists none. An unreadable
 * record (a power cut before its bytes reached the disk) names no receipt
 * to remove; its owner's death alone still proves the folder abandoned. */
function recordedReceipts(directory:string):string[]{
  let record:unknown;
  try{record=JSON.parse(readFileSync(join(directory,"owner.json"),"utf8"));}
  catch(error){if((error as NodeJS.ErrnoException).code==="ENOENT"||error instanceof SyntaxError)return [];throw error;}
  const receipts=record&&typeof record==="object"&&"receipts" in record?record.receipts:undefined;
  if(!Array.isArray(receipts))return [];
  return receipts.filter((path:unknown):path is string=>typeof path==="string"&&isAbsolute(path)&&resolve(path)===path&&SOURCE_RECEIPT.test(path));
}

/** Collect the source folders of owners that ended without their finally
 * (SIGKILL, an OOM kill, a power cut). Each is claimed by one atomic rename
 * into a folder named by this collector, so concurrent collectors never
 * share a removal; a collector that dies leaves a claim that is collected
 * the same way. */
function collectDeadSources(parent:string,owner:OwnerIdentity):void{
  for(const name of readdirSync(parent)){
    const named=namedOwner(SOURCE_FOLDER.exec(name));
    if(!named||!ownerDead(named,owner.boot))continue;
    const claim=mkdtempSync(join(parent,`collect-${ownerLabel(owner)}-`));
    try{renameSync(join(parent,name),claim);}
    catch(error){
      if((error as NodeJS.ErrnoException).code!=="ENOENT")throw error;
      rmdirSync(claim);continue; // Another collector claimed it first.
    }
    for(const receipt of recordedReceipts(claim))rmSync(receipt,{force:true});
    rmSync(claim,{recursive:true,force:true});
  }
}

function endpoints(repo: string, range: string): [string, string] {
  const parts = range.split("..");
  if (parts.length !== 2 || parts.some(p => !p || p.startsWith("."))) throw new Error(`--range wants A..B, got ${range}`);
  return parts.map(ref => git(repo, "rev-parse", "--verify", "--end-of-options", `${ref}^{commit}`)) as [string, string];
}

type CommitView = RuleView | { unknown: string };

function readView(value: unknown, revision: string): RuleView {
  const view = value as RuleView;
  const strings = (value: unknown): value is string[] => Array.isArray(value) && value.every(s => typeof s === "string");
  if (!view || typeof view !== "object" || view.revision !== revision || !view.checks || !strings(view.catalogue)
      || (view.checks.steps !== "all" && !strings(view.checks.steps))
      || (view.checks.interop !== null && typeof view.checks.interop !== "string")
      || (view.checks.doctests != null && typeof view.checks.doctests !== "string")
      || (view.checks.tooling != null && typeof view.checks.tooling !== "string")
      || (view.checks.rust != null && typeof view.checks.rust !== "string")
      || (view.corpusProjects !== undefined && view.corpusProjects !== "declared" && view.corpusProjects !== "checked")
      || (view.rustCompilePaths !== undefined && !strings(view.rustCompilePaths))
      || !Array.isArray(view.rules) || view.rules.some(r => !r || typeof r.name !== "string" || !strings(r.paths) || !strings(r.steps) || !Array.isArray(r.arms))) {
    throw new Error(`invalid owed selection at ${revision}`);
  }
  const problem = stepSuccessorProblem(view.successors, view.catalogue);
  if (problem) throw new Error(`invalid owed selection at ${revision}: ${problem}`);
  if(view.selector){
    if(view.selector.decision!==undefined)view.selector.decision=readRustRecordDecision(view.selector.decision);
    if(view.selector.identity!==null&&(typeof view.selector.identity!=="string"||!/^[a-f0-9]{64}$/.test(view.selector.identity)))throw new Error(`invalid selector identity at ${revision}`);
    if(view.selector.existing?.selector)throw new Error(`recursive selector view at ${revision}`);
    view.selector.existing=readView(view.selector.existing,revision);
  }
  return view;
}

/** A removal is reviewed in the tip's policy, never inferred from its absence. */
export function stepSuccessorProblem(value: unknown, catalogue: readonly string[]): string | null {
  if (value === undefined) return null; // Historical endpoints have no declarations.
  if (!value || typeof value !== "object" || Array.isArray(value)) return "step successors must be a table";
  for (const [old, declaration] of Object.entries(value)) {
    if (!old || catalogue.includes(old)) return `step successor key ${old} is still a current step`;
    if (!declaration || typeof declaration !== "object" || Array.isArray(declaration)
        || Object.keys(declaration).some(key => key !== "steps" && key !== "reason")) return `invalid step successor declaration for ${old}`;
    const { steps, reason } = declaration as { steps?: unknown; reason?: unknown };
    if (!Array.isArray(steps) || steps.some(step => typeof step !== "string") || new Set(steps).size !== steps.length) return `invalid step successors for ${old}`;
    for (const step of steps) if (!catalogue.includes(step)) return `step successor ${step} for ${old} is not a current step`;
    if (reason !== undefined && (typeof reason !== "string" || !reason.trim())) return `step retirement ${old} needs a nonempty reason`;
    if (!steps.length && reason === undefined) return `step retirement ${old} needs a reason`;
  }
  return null;
}

export function unionViews(views: RuleView[]): Checks {
  if (views.length !== 2) throw new Error("range selection needs both endpoint views");
  // Both endpoints answer one question in one corpus mode; views read in
  // different modes are never compared.
  const [from, to] = views as [RuleView, RuleView];
  if (from.corpusProjects && to.corpusProjects && from.corpusProjects !== to.corpusProjects)
    throw new Error(`range endpoints read the corpus projects differently: ${from.corpusProjects} at ${from.revision}, ${to.corpusProjects} at ${to.revision}`);
  const tip = views[1], problem = stepSuccessorProblem(tip.successors, tip.catalogue);
  if (problem) throw new Error(problem);
  // Expand before union. Only the tip's explicit declaration can transfer a
  // removed base obligation; absence alone can never discard a check.
  const expanded = views.map(v => ({ ...v.checks, steps: v.checks.steps === "all" ? v.catalogue : v.checks.steps }));
  expanded[0].steps = expanded[0].steps.flatMap(step => {
    if (tip.catalogue.includes(step)) return [step];
    if (!tip.successors || !Object.hasOwn(tip.successors, step)) throw new Error(`step ${step} is owed by main's rules and removed by this change with no declared successor`);
    const successors = tip.successors[step].steps;
    // A replacement carries the whole check, regardless of an independently
    // selected project/crate subset in either endpoint.
    if (successors.includes("interop")) expanded[0].interop = null;
    if (successors.includes("doctests")) expanded[0].doctests = null;
    if (successors.includes("tooling")) expanded[0]!.tooling = null;
    if (successors.includes("tests")) expanded[0]!.rust = null;
    return successors;
  });
  const joined = unionChecks(expanded[0], expanded[1]);
  const every = views.some(v => v.checks.steps === "all");
  if (every && joined.steps !== "all" && joined.steps.every(s => views[1].catalogue.includes(s))) joined.steps = "all";
  return joined;
}

type SelectorSources = { shared: string; directory: string; prepare: (index: number) => string };

/** One synchronous lifetime for committed selector sources. Each endpoint is
 * prepared once by its own ordinary linker; no working-tree output is copied.
 * Callers receive the exact catalog from that preparation, never ambient trust.
 * `installation` is the environment that names the dependency cache: the
 * linker child receives it, and every in-process cache path reads it. */
export function withSelectorSources<T>(repo:string,revisions:readonly string[],operation:(sources:SelectorSources)=>T,installation:NodeJS.ProcessEnv=process.env):T{
  if(!revisions.length||revisions.length>2||revisions.some(revision=>!/^[a-f0-9]{40,64}$/.test(revision)))throw Error('selector sources need one or two resolved commits');
  const parent = join(homedir(), ".cache/nts-owed-range");
  const shared=dirname(git(repo,"rev-parse","--path-format=absolute","--git-common-dir"));
  const owner=infrastructure("selector owner identity",()=>ownIdentity(bootIdentity()));
  const dependencyReceipts:string[]=[];
  const pins:string[]=[];
  let directory:string|undefined;
  // All registrations are private to the directory. Removing it also
  // collects a partially created endpoint, without consulting shared state.
  // Idempotent: what is removed leaves its list, so a repeat removes the rest.
  const release=():unknown[]=>{
    const errors:unknown[]=[];
    if(directory!==undefined)try{infrastructure("selector cleanup",()=>rmSync(directory!,{recursive:true,force:true}));directory=undefined;}catch(error){errors.push(error);}
    for(const path of dependencyReceipts.splice(0))try{infrastructure('selector installation receipt cleanup',()=>rmSync(path,{force:true}));}catch(error){errors.push(error);dependencyReceipts.push(path);}
    for(const ref of pins.splice(0))try{git(repo,"update-ref","-d",ref);}catch(error){errors.push(error);}
    return errors;
  };
  // The command owner holds a terminating signal until this synchronous
  // lifetime has unwound through finally; its drain releases anything left.
  const unregister=registerCommandCloser("selector sources",{close:()=>{
    const errors=release();
    if(errors.length)throw new AggregateError(errors,`selector sources cleanup failed: ${errors.map(String).join('; ')}`);
  }});
  let result:T|undefined;
  const errors:unknown[]=[];
  const prepared=new Set<number>();
  try {
    infrastructure("selector directory",()=>{mkdirSync(parent,{recursive:true});collectDeadSources(parent,owner);});
    const own=directory=infrastructure("selector directory",()=>mkdtempSync(join(parent,`range-${ownerLabel(owner)}-`)));
    const prefix=selectorPins(repo,owner,basename(own).slice(-6));
    for(const [index,revision]of revisions.entries()){
      const ref=`${prefix}/${index===0?'base':'tip'}`;
      git(repo,'update-ref',ref,revision,'0'.repeat(revision.length));pins.push(ref);
    }
    const registry=join(own,"registry.git");
    const objects=git(repo,'rev-parse','--path-format=absolute','--git-path','objects');
    git(own,'init','--quiet','--bare','--template=',registry);
    // Git's alternates format uses C-quoted byte paths, including whitespace.
    infrastructure("selector object store",()=>writeFileSync(join(registry,"objects/info/alternates"),`"${Array.from(Buffer.from(objects),byte=>`\\${byte.toString(8).padStart(3,"0")}`).join("")}"\n`));
    const created=Date.now();
    const record=():SourceRecord=>({version:3,pid:owner.pid,start:owner.start,boot:owner.boot,created,repo:shared,registry,pins:[...pins],receipts:[...dependencyReceipts]});
    infrastructure("selector owner record",()=>writeSourceRecord(own,record()));
    result=operation({shared,directory:own,prepare(index){
      if(!Number.isInteger(index)||index<0||index>=revisions.length||prepared.has(index))throw Error('selector source preparation must name one unused endpoint');
      prepared.add(index);const revision=revisions[index]!;
      const tree=join(own,`${basename(own)}-${index}`);
      git(registry,'worktree','add','--quiet','--detach',tree,revision);
      if(existsSync(join(tree,'pnpm-lock.yaml'))){
        infrastructure('selector inputs',()=>{
          dependencyReceipts.push(installationIdentityPath(shared,tree,installation),installationCatalogPath(shared,tree,installation));
          // Recorded before the linker can write them, for a collector after SIGKILL.
          writeSourceRecord(own,record());
          linkTree(tree,'work',shared,{env:installation});
        });
      }
      return tree;
    }});
    if(result&&typeof (result as {then?:unknown}).then==='function')throw Error('selector source callback must be synchronous');
  } catch(error){errors.push(error);}
  finally {
    errors.push(...release());
    // Anything a failed removal kept stays with the command owner's drain.
    if(directory===undefined&&!dependencyReceipts.length)unregister();
  }
  if(errors.length)throw new AggregateError(errors,`selector sources failed; no source authority was granted: ${errors.map(String).join('; ')}`);
  return result!;
}

/** The writer and its consumers assess one immutable HEAD source and its
 * ordinary verified installation, independently from the candidate body. */
export type CommittedSelectorSource={tree:string;revision:string;dependencyCatalog:ReturnType<typeof installationCatalogTrust>};
type EndpointTrust=RustSelectorTrust&{projectBase?:Pick<CommittedSelectorSource,'tree'|'revision'>;corpusProjects?:CorpusProjects;corpusChanges?:string[]};
function projectBaseSource(value:unknown):EndpointTrust['projectBase']{
  if(value===undefined)return;
  if(!value||typeof value!=='object'||!('tree'in value)||typeof value.tree!=='string'||!isAbsolute(value.tree)||resolve(value.tree)!==value.tree
      ||!('revision'in value)||typeof value.revision!=='string'||!/^([a-f0-9]{40}|[a-f0-9]{64})$/.test(value.revision))throw Error('invalid committed project base source');
  return {tree:value.tree,revision:value.revision};
}
export function withCommittedSelectorSource<T>(repo:string,operation:(source:CommittedSelectorSource)=>T,installation:NodeJS.ProcessEnv=process.env):T{
  const revision=git(repo,'rev-parse','--verify','--end-of-options','HEAD^{commit}');
  return withSelectorSources(repo,[revision],sources=>{
    const tree=sources.prepare(0),dependencyCatalog=infrastructure('selector committed installation catalog identity',()=>installationCatalogTrust(sources.shared,tree,installation));
    return operation({tree,revision,dependencyCatalog});
  },installation);
}

/** Coverage asks current-tree rules, with one committed HEAD for deletion
 * comparisons and one accepted main snapshot for the decision. */
export function withCoverageSelector<T>(repo:string,operation:(trust:EndpointTrust,acceptedRevision:string)=>T):T{
  const accepted=infrastructure('coverage selector accepted record identity',()=>acceptedRustSelectorSnapshot(repo));
  const dependencyCatalog=infrastructure('coverage selector installation catalog identity',()=>selectorDependencyCatalog(repo));
  return withCommittedSelectorSource(repo,projectBase=>operation({acceptedRustRecordBlob:accepted.blob,dependencyCatalog,projectBase},accepted.revision));
}

/** One endpoint question for the fan-out: its tree, revision and stdin. */
type EndpointQuestion={tree:string;revision:string;input:string};
/** What one endpoint process did: its exit or signal and its output, or why it could not run. */
type EndpointAnswer={status:number|null;signal:string|null;stdout:string;stderr:string;error?:string};
type RequestSerializer = (value: unknown) => string;
const ENDPOINT_OUTPUT_LIMIT=64<<20;

// Request and reply files live in the source owner's private directory. Only
// the bounded terminal reply crosses the fan-out's stdout for a batch.
type Batch = { directory: string; count: number };
type EndpointBatch = Batch & { answers: string };
type CommitSelection = Pick<RangeSelection, "checks" | "views"> | { unknown: string };
const batchFile = (directory: string, index: number) => join(directory, `${index}.json`);
const batchAnswers = (directory: string, endpoint: number) => join(directory, `answers-${endpoint}`);

/**
 * Asks each endpoint's rules, in its own prepared tree, the question
 * `request` holds (the changes, or a batch of them), with that endpoint's
 * trust; returns each endpoint's answer text. Both trees are prepared
 * first (the tip's trust names the base's catalog and tree); then one
 * fan-out process watches each endpoint's progress independently.
 */
function askEndpoints(repo:string,revisions:readonly [string,string],sources:SelectorSources,request:{ changes: PathChange[] } | { batch: Batch },paths:Iterable<string>,installation:NodeJS.ProcessEnv,serializeRequest:RequestSerializer=JSON.stringify):{answers:string[];trees:string[]}{
  const acceptedRustRecord=infrastructure('selector accepted record identity',()=>acceptedRustSelectorIdentity(repo));
  const questions:EndpointQuestion[]=[];let dependencyCatalog:RustSelectorTrust['dependencyCatalog']=null,projectBase:EndpointTrust['projectBase'],corpusProjects:CorpusProjects='checked';
  for(const [index,revision]of revisions.entries()){
    const tree=sources.prepare(index);
    if(index===0){
      dependencyCatalog=infrastructure('selector base installation catalog identity',()=>installationCatalogTrust(sources.shared,tree,installation));projectBase={tree,revision};
      // Decided once, from the range's changes and the base's catalog pins; both
      // endpoints read in it. An invalid catalog proves nothing declared: the
      // endpoints, which own its validation, read it 'checked'. Any other
      // failure to read it is the selector's own.
      let pins:ReadonlySet<string>|null=null;
      try{pins=installationPins(tree,dependencyCatalog??null);}catch(error){if(!(error instanceof InvalidInstallationCatalog))throw error;}
      corpusProjects=corpusProjectsFor(paths,pins);
    }
    // A declared graph still reads checked the corpus requests these paths declare.
    const trust:EndpointTrust={acceptedRustRecordBlob:acceptedRustRecord?.blob??null,dependencyCatalog,projectBase,corpusProjects,
      ...(corpusProjects==='declared'?{corpusChanges:[...new Set(paths)].sort()}:{})};
    const body = "batch" in request ? { batch: { ...request.batch, answers: batchAnswers(request.batch.directory, index) } } : request;
    questions.push({tree,revision,input:serializeRequest({version:1,...body,...trust})});
  }
  const env=process.env;
  const answers=withCargoConfigurationSync([...questions.map(question=>question.tree),...(env.NTS_TEST_SCRATCH_ROOT?[env.NTS_TEST_SCRATCH_ROOT]:[])],env,()=>
    readEndpointAnswers(questions,env,serializeRequest));
  // In endpoint order: the base's failure is reported before the tip's.
  return {trees:questions.map(question=>question.tree),answers:answers.map((answer,index)=>{
    const revision=questions[index]!.revision;
    const exited=`selector endpoint ${revision} ${answer.error?`could not run: ${answer.error}`:answer.signal?`stopped by ${answer.signal}`:`exited ${answer.status}`}: ${answer.stderr.trim()}`;
    if(answer.error||answer.signal||answer.status===null||answer.status===INFRASTRUCTURE_EXIT)
      throw new SelectionInfrastructureError(`selector worker unavailable at ${revision}: ${exited}`);
    if(answer.status!==0)throw new Error(`cannot evaluate owed rules at ${revision}: ${exited}`);
    return answer.stdout;
  })};
}

function readEndpointAnswers(questions:readonly EndpointQuestion[],env:NodeJS.ProcessEnv,serializeRequest:RequestSerializer):EndpointAnswer[]{
  // The trusted fan-out writes its terminal reply after both owned commands
  // close. Its endpoint supervisors decide when either command is wedged.
  const purpose="selector endpoints";
  const result=infrastructure(purpose,()=>{
    const result=spawnSync(process.execPath,[SELF,"--endpoints"],{
      cwd:questions[0]!.tree,env,input:serializeRequest(questions),encoding:"utf8",stdio:["pipe","pipe","pipe"],
      maxBuffer:questions.length*2*ENDPOINT_OUTPUT_LIMIT,
    });
    if(result.error)throw result.error;
    if(result.signal)throw new Error(`fan-out stopped by ${result.signal}`);
    if(result.status===null)throw new Error('fan-out ended without an exit status');
    return result;
  });
  const reply=selectorOutput(purpose,result);
  return infrastructure(purpose,()=>{
    const answers:unknown=JSON.parse(reply);
    const valid=(answer:unknown):answer is EndpointAnswer=>!!answer&&typeof answer==='object'
      &&'status'in answer&&(answer.status===null||Number.isInteger(answer.status))&&'signal'in answer&&(answer.signal===null||typeof answer.signal==='string')
      &&'stdout'in answer&&typeof answer.stdout==='string'&&'stderr'in answer&&typeof answer.stderr==='string'&&(!('error'in answer)||typeof answer.error==='string');
    if(!Array.isArray(answers)||answers.length!==questions.length||!answers.every(valid))throw new Error('invalid fan-out answer');
    return answers;
  });
}

/** The fan-out reports one terminal result per owned endpoint process group. */
async function fanOut(questions:readonly EndpointQuestion[],env:NodeJS.ProcessEnv):Promise<EndpointAnswer[]>{
  const cancellation=new AbortController();
  let answers:Promise<EndpointAnswer[]>|undefined;
  const unregister=registerCommandCloser('selector endpoint groups',{
    cancel:()=>cancellation.abort(),
    close:async()=>{await answers;},
  });
  answers=Promise.all(questions.map(async ({tree,revision,input})=>{
    try {
      const {status,signal,stdout,stderr,error,hung}=await activeCommand(process.execPath,[SELF,"--endpoint",tree,revision],{
        cwd:tree,env,input,signal:cancellation.signal,budgetOwner:'none',maxCombinedBuffer:ENDPOINT_OUTPUT_LIMIT,
      });
      return {status,signal,stdout,stderr,error:hung??error?.message};
    } catch (error) {
      return {status:null,signal:null,stdout:"",stderr:"",error:String(error)};
    }
  }));
  try{return await answers;}
  finally{unregister();}
}

/**
 * Each commit's own reach, for the culprit search: every commit's changes
 * (from its first parent) asked of the rules at both ends of the range,
 * `base` and `tip`, each end's graph built once (about two minutes) and then
 * asked each commit's paths (a fraction of a second each), where one
 * selectRange per commit builds both graphs again. A rule change inside the
 * range that neither end has is not seen; the search's proof catches what
 * that misses.
 */
export function selectEach(repo:string,base:string,tip:string,commits:readonly string[],installation:NodeJS.ProcessEnv=process.env,serializeRequest:RequestSerializer=JSON.stringify):Map<string,CommitSelection>{
  const [from,to]=endpoints(repo,`${base}..${tip}`);
  return withSelectorSources(repo,[from,to],sources=>{
    const directory = join(sources.directory, "batch");
    infrastructure("selector batch directory", () => mkdirSync(directory));
    const paths = new Set<string>();
    for (const [index, commit] of commits.entries()) {
      const changes = infrastructure("selector committed paths", () => committedChanges(repo, `${commit}^`, commit));
      for (const change of changes) paths.add(change.path);
      infrastructure(`selector batch request for ${commit}`, () => writeFileSync(batchFile(directory, index), serializeRequest(changes)));
    }

    // One mode for the whole batch: 'checked' when any commit needs it.
    const revisions = [from, to] as const;
    askEndpoints(repo,revisions,sources,{batch:{directory,count:commits.length}},paths,installation,serializeRequest);
    const each = new Map<string, CommitSelection>();
    for (const [index, commit] of commits.entries()) {
      const views = revisions.map((revision, endpoint): CommitView => infrastructure(`selector batch answer for ${commit} at ${revision}`, () => {
        const view: unknown = JSON.parse(readFileSync(batchFile(batchAnswers(directory, endpoint), index), "utf8"));
        if (view && typeof view === "object" && "unknown" in view) {
          if (typeof view.unknown !== "string") throw new Error("invalid unknown owed selection");
          return { unknown: view.unknown };
        }
        return readView(view, revision);
      }));
      const unknown = views.find(view => "unknown" in view);
      each.set(commit, unknown ?? { checks: unionViews(views as RuleView[]), views: views as RuleView[] });
    }
    return each;
  },installation);
}

export function selectRange(repo:string,range:string,installation:NodeJS.ProcessEnv=process.env):RangeSelection{
  const [base,tip]=endpoints(repo,range);
  const acceptedRustRecord=infrastructure('selector accepted record identity',()=>acceptedRustSelectorIdentity(repo));
  const changes=infrastructure('selector committed paths',()=>committedChanges(repo,base,tip));
  return withSelectorSources(repo,[base,tip],sources=>{
    const {answers,trees}=askEndpoints(repo,[base,tip],sources,{changes},changes.map(change=>change.path),installation);
    const views=answers.map((text,index)=>readView(JSON.parse(text),index?tip:base));
    // Code and policy data are unchanged: candidate reach for an added path
    // is the same selector evaluated in the tree where that path exists.
    // Existing paths retain their independent base obligations.
    const identity=views[0].selector?.identity;
    const stable=identity&&identity===views[1].selector?.identity;
    const rustRecords=views.flatMap(view=>view.selector?.decision?[{revision:view.revision,decision:view.selector.decision}]:[]);
    if(stable)views[0]=views[0].selector!.existing;
    // The candidate is the tree the landing builds: a crate or target only
    // the base has (a deleted or renamed crate) cannot be asked of it.
    const {checks,absent}=resolveInCandidate(unionViews(views),endpoint=>{
      const tree=trees[endpoint==='base'?0:1]!,env=process.env;
      return infrastructure(`selector ${endpoint} Cargo workspace`,()=>withCargoConfigurationSync([tree,...(env.NTS_TEST_SCRATCH_ROOT?[env.NTS_TEST_SCRATCH_ROOT]:[])],env,()=>cargoWorkspace(tree,env)));
    });
    return { base, tip, checks, views,acceptedRustRecord:acceptedRustRecord??null,
      ...(absent.doctests.length||absent.rust.length?{absent}:{}),
      ...(rustRecords.length?{rustRecords}:{}),
      ...(stable?{candidateNewPaths:{identity,paths:changes.filter(change=>change.added).map(change=>change.path)}}:{}) };
  },installation);
}

/** The endpoint's rules, loaded and self-tested, as a question of changed paths. */
async function rulesAt(tree: string, revision: string, trust: EndpointTrust) {
  const m = await import(pathToFileURL(join(tree, "tooling/gate/owed.mjs")).href);
  for (const name of ["owed", "gateSteps", "allSteps"]) {
    if (typeof m[name] !== "function") throw new Error(`owed.mjs lacks ${name} at ${revision}`);
  }
  // Older rules returned null on Cargo failure. Check before their self-test,
  // which otherwise misreports the missing graph as a broken step-order rule.
  if (existsSync(join(tree, "Cargo.toml")) && typeof m.crates === "function" && m.crates() === null) {
    throw new SelectionInfrastructureError(`Cargo metadata is unavailable at ${revision}; dependency reach is unknown`);
  }
  if (typeof m.selfTest === "function") {
    const broken = m.selfTest(trust);
    if (broken) throw new Error(`rule self-test failed at ${revision}: ${broken}`);
  } else {
    // Historical rule modules exposed their checks only through this command.
    selectorQuestion(process.execPath, [join(tree, "tooling/gate/owed.mjs"), "--self-test"],
      {purpose:`historical selector self-test ${revision}`,cwd:tree,stdio:["ignore","pipe","pipe"]});
  }
  // Rules that know the corpus region read it in the range's mode and echo
  // it; a declared graph never answers a change in the region.
  const corpus=typeof m.corpusMode==="function"?trust.corpusProjects??"checked":undefined;
  const select=(paths:PathChange[]):RuleView=>{
    if(corpus==="declared"&&m.corpusMode(paths,trust)!=="declared")throw new Error(`a declared corpus graph was asked a change in the corpus region at ${revision}`);
    const rules: Rule[] = m.owed(paths,trust);
    const projects = typeof m.interopOwed==="function"?m.interopOwed(rules):null;
    const doctests = [...new Set(rules.flatMap(r => r.doctests ?? []))];
    // Older rules owe the whole tooling suite: no scope.
    const tooling = typeof m.toolingOwed==="function"?m.toolingOwed(rules):null;
    // Older rules owe every Rust test target: no scope.
    const rust = typeof m.rustOwed==="function"?m.rustOwed(rules):null;
    const rustCompilePaths = typeof m.rustCompilePaths==="function" ? m.rustCompilePaths(paths) : undefined;
    return { revision, checks: { steps: rules.some(r => r.full && r.wide) ? "all" : m.gateSteps(rules),
      interop: Array.isArray(projects) && projects.length ? projects.join(" ") : null,
      doctests: doctests.length ? doctests.join(" ") : null,
      tooling: Array.isArray(tooling) && tooling.length ? tooling.join("\n") : null,
      rust: Array.isArray(rust) && rust.length ? rust.join("\n") : null },
      catalogue: m.allSteps(), ...(m.STEP_SUCCESSORS === undefined ? {} : { successors: m.STEP_SUCCESSORS }),
      ...(corpus ? { corpusProjects: corpus } : {}),
      ...(rustCompilePaths === undefined ? {} : { rustCompilePaths }), rules };
  };
  return { m, select };
}

/**
 * A batch of questions of one endpoint's rules, its graph built once: one
 * view per change set. A question these rules cannot answer (a deleted path
 * judged against the range's base tree rather than its own commit's parent)
 * is unknown, never a failure of the others; an infrastructure failure is the
 * whole batch's.
 */
async function endpointEach(tree: string, revision: string, batch: EndpointBatch, trust: EndpointTrust): Promise<void> {
  const { select } = await rulesAt(tree, revision, trust);
  infrastructure("selector batch answer directory", () => mkdirSync(batch.answers));
  for (let index = 0; index < batch.count; index++) {
    const changes = infrastructure(`selector batch request ${index + 1} at ${revision}`, () => {
      const value: unknown = JSON.parse(readFileSync(batchFile(batch.directory, index), "utf8"));
      if (!Array.isArray(value)) throw new Error("invalid owed batch request");
      return value as PathChange[];
    });
    let view: CommitView;
    try { view = select(changes); }
    catch (error) {
      if (selectionInfrastructure(error)) throw error;
      view = { unknown: String(error).split("\n")[0]! };
    }
    infrastructure(`selector batch answer ${index + 1} at ${revision}`, () => writeFileSync(batchFile(batch.answers, index), JSON.stringify(view)));
  }
}

async function endpoint(tree: string, revision: string, changes:PathChange[],trust:EndpointTrust): Promise<RuleView> {
  const loaded=new Map<string,string>();let complete=true;
  const hooks=registerHooks({load(url,context,next){
    const result=next(url,context);
    if(url.startsWith("file:")) {
      const path=fileURLToPath(url),local=relative(tree,path);
      const key=local!==".."&&!local.startsWith("../")&&!local.startsWith("/")?local:`external:${path}`;
      if(result.source===undefined||result.source===null)complete=false;
      else loaded.set(key,createHash("sha256").update(result.source).digest("hex"));
    }
    return result;
  }});
  try {
  const { m, select } = await rulesAt(tree, revision, trust);
  const full=select(changes);
  const declared=Array.isArray(m.SELECTOR_POLICY_DATA);
  const existing=declared?select(changes.filter(change=>!change.added)):full;
  // An old or undeclared policy keeps the ordinary endpoint union. Source
  // loads include transitive ESM/CommonJS imports; data inputs are explicit.
  if(!declared||m.SELECTOR_POLICY_DATA.some(path=>typeof path!=="string"||path.startsWith("/")||path.split("/").includes("..")))complete=false;
  else for(const path of m.SELECTOR_POLICY_DATA) {
    const bytes=infrastructure(`selector policy input ${path}`,()=>existsSync(join(tree,path))?readFileSync(join(tree,path)):null);
    loaded.set(`data:${path}`,bytes===null?"absent":createHash("sha256").update(bytes).digest("hex"));
  }
  const identity=complete?createHash("sha256").update(JSON.stringify([...loaded].sort(([a],[b])=>a<b?-1:a>b?1:0))).digest("hex"):null;
  const decision=typeof m.rustRecordDecision==='function'?m.rustRecordDecision(trust):undefined;
  return {...full,selector:{identity,existing,...(decision===undefined?{}:{decision:readRustRecordDecision(decision)})}};
  }finally{hooks.deregister();}
}

runAsCommand(import.meta.url,async()=>{
  try {
    const [operation, tree, revision, ...rest] = process.argv.slice(2);
    if (operation === "--endpoints" && tree === undefined) {
      const questions:unknown=JSON.parse(readFileSync(0,"utf8"));
      if(!Array.isArray(questions)||!questions.length||questions.some(question=>!question||typeof question!=="object"||typeof question.tree!=="string"||!isAbsolute(question.tree)
        ||typeof question.revision!=="string"||!/^[a-f0-9]{40,64}$/.test(question.revision)||typeof question.input!=="string"))throw new Error("invalid owed endpoints invocation");
      process.stdout.write(JSON.stringify(await fanOut(questions as EndpointQuestion[],process.env)));
      return;
    }
    if (operation !== "--endpoint" || !tree || !revision || rest.length) throw new Error("invalid owed endpoint invocation");
    const input:unknown=JSON.parse(readFileSync(0,"utf8"));
    // A historical request has no accepted-record capability. Absence stays
    // explicit; the private endpoint never consults its own main or shell.
    let changes:PathChange[]|undefined,batch:EndpointBatch|undefined,trust:EndpointTrust;
    if(Array.isArray(input)){changes=input;trust={acceptedRustRecordBlob:null,dependencyCatalog:null};}
    else{
      if(!input||typeof input!=='object'||!('version'in input)||input.version!==1
        ||!('acceptedRustRecordBlob'in input)||input.acceptedRustRecordBlob!==null&&(typeof input.acceptedRustRecordBlob!=='string'
        ||!/^([a-f0-9]{40}|[a-f0-9]{64})$/.test(input.acceptedRustRecordBlob)))throw Error('invalid owed endpoint trust input');
      if ('changes' in input && Array.isArray(input.changes)) changes = input.changes as PathChange[];
      else if ('batch' in input && input.batch && typeof input.batch === 'object') {
        const value = input.batch;
        if (!('directory' in value) || typeof value.directory !== 'string' || !isAbsolute(value.directory)
          || !('answers' in value) || typeof value.answers !== 'string' || !isAbsolute(value.answers)
          || !('count' in value) || typeof value.count !== 'number' || !Number.isSafeInteger(value.count) || value.count < 0)
          throw Error('invalid owed endpoint batch');
        batch = { directory: value.directory, answers: value.answers, count: value.count };
      } else throw Error('invalid owed endpoint question');
      const corpusProjects='corpusProjects'in input?input.corpusProjects:undefined;
      if(corpusProjects!==undefined&&corpusProjects!=='declared'&&corpusProjects!=='checked')throw Error('invalid owed endpoint corpus mode');
      const corpusChanges='corpusChanges'in input?input.corpusChanges:undefined;
      if(corpusChanges!==undefined&&(corpusProjects!=='declared'||!Array.isArray(corpusChanges)||corpusChanges.some(path=>typeof path!=='string')))throw Error('invalid owed endpoint corpus changes');
      trust={acceptedRustRecordBlob:input.acceptedRustRecordBlob,
        dependencyCatalog:readDependencyCatalogTrust('dependencyCatalog'in input?input.dependencyCatalog:null),
        projectBase:projectBaseSource('projectBase'in input?input.projectBase:undefined),
        ...(corpusProjects===undefined?{}:{corpusProjects}),...(corpusChanges===undefined?{}:{corpusChanges:corpusChanges as string[]})};
    }
    if (batch) await endpointEach(tree, revision, batch, trust);
    else process.stdout.write(JSON.stringify(await endpoint(tree, revision, changes!, trust)));
  } catch (error) { console.error(String(error)); process.exitCode = selectionInfrastructure(error) ? INFRASTRUCTURE_EXIT : 1; }
});
