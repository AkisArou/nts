// Audit the owned source superset as well as entry closures. Dynamic launches,
// generated scripts and shells cannot hide a reader outside an import graph.
import {readFileSync,readdirSync,existsSync,renameSync,writeFileSync} from 'node:fs';
import {dirname,isAbsolute,join,relative,resolve,sep} from 'node:path';
import {fileURLToPath,pathToFileURL} from 'node:url';
import {createRequire} from 'node:module';
import {shellCommands,shellNodeInvocations} from './shell-commands.ts';
import {movedEnvironmentImportProblems} from './environment-imports.ts';
import {oracleEntryFacts,auditOracleEntries,type OracleEntryFacts} from './oracle-entry-audit.ts';
import {inspectCargoTestCalls,inspectShellCargoTests} from './test-profile-audit.ts';
import {inspectCargoCalls,inspectShellCargoCalls} from './cargo-audit.ts';
import {inspectCommandSignals,inspectSignalSends,inspectShellSignalSends} from './command-signals.ts';
import type {Node} from 'typescript/ast';
import {SourceFacts,GeneratedSourceFacts,inspectSourceBatches,sourceSyntax,type SourceInput} from './source-facts.ts';
import type {ModuleDeclarations} from './module-closure.ts';
import {inspectFixtureCopies,fixtureCopyProblems,type FixtureCopy} from './test-fixture-copies.ts';
import {inspectRecordPublications,type RecordPublication} from './test-readiness.ts';
import {auditModuleAsync,inspectModuleAsync,type ModuleAsyncFacts} from './module-async.ts';
import {HOST_READ_OWNERS,KERNEL_WIRING_TESTS} from './test-host-owners.ts';
import {inspectCgroupReads,cgroupReadProblems,type CgroupRead,type CgroupReadAllowance} from './cgroup-read-audit.ts';
import {inspectProcessStatPaths,processStatPathProblems,type ProcessStatPath} from './process-stat-audit.ts';
import {acceptedRevision,acceptedRevisionData} from './accepted-revision-data.ts';
import {rankSliceWriterProblems} from './rank-slice-writers.ts';
import {slicePlacementProblems,temporaryLaunchProblems} from './slice-placers.ts';
const CGROUP_ALLOWANCES=new URL('./cgroup-read-allowlist.json',import.meta.url);
const ACCEPTED_CGROUP_ALLOWANCES=acceptedRevisionData(new URL('./cgroup-read-allowlist.json',import.meta.url));
const MANAGER_DEBT=new URL('./user-manager-spawn-debt.json',import.meta.url);
const ACCEPTED_MANAGER_DEBT=acceptedRevisionData(new URL('./user-manager-spawn-debt.json',import.meta.url));
import {inspectCommandForwarders,inspectGitInvocations,inspectShellGit,inspectGeneratedGitShells,inspectPythonGit,gitInvocationProblems,parseGitDebt,GIT_DEBT_FILE,EMPTY_GIT_DEBT,type GitInvocation,type GitDebt} from './git-observations.ts';

export type HostReadKind='disk'|'machine'|'kernel'|'clock'|'environment'|'fixture-constructor'|'user-manager'|LiveFormKind;
/** The forms by which a test's verdict came to depend on the machine (#1847),
 * ratcheted in their own debt file that may only shrink against accepted main:
 * - `date`: the live calendar date, `new Date()` or `Date()`, in a test or a
 *   module it reaches, instead of an owned `wallClock` (#1805);
 * - `deadline`: a wall-clock bound in test code other than the shared
 *   `TEST_HANG_MS` guard, a `timeoutMs` option, `hangDeadline` or
 *   `AbortSignal.timeout`, which machine load can exceed (#1774);
 * - `live-observation`: a `{kind:'live'}` host observation selected in test
 *   code, which reads the machine's cgroups, clock or processes (#1844, #1585).
 * A kernel-wiring control opts in by name in KERNEL_WIRING_TESTS. */
export const LIVE_FORM_KINDS=['date','deadline','live-observation'] as const;
export type LiveFormKind=(typeof LIVE_FORM_KINDS)[number];
const liveForm=(kind:HostReadKind):kind is LiveFormKind=>(LIVE_FORM_KINDS as readonly string[]).includes(kind);
export type HostRead={file:string;line:number;kind:HostReadKind;source:string;generated:boolean};
export type HostDebt=Record<string,Partial<Record<HostReadKind,number>>>;
export const HOST_DEBT=relative(fileURLToPath(new URL('../..',import.meta.url)),fileURLToPath(new URL('./test-host-debt.json',import.meta.url))).split(sep).join('/');
const LIVE_DEBT=new URL('./test-live-debt.json',import.meta.url);
const ACCEPTED_LIVE_DEBT=acceptedRevisionData(new URL('./test-live-debt.json',import.meta.url));
// These are product implementations or benchmark subjects, not the instrument.
// Their clocks and machine APIs are behaviour nts compiles or measures.
export const HOST_AUDIT_EXCLUDED_ROOTS={
  'runtime/':'nts runtime library and its program/tool inputs',
  'benchmarks/common/':'benchmark subjects whose behaviour includes reading time',
} as const;
const excluded=(file:string)=>Object.keys(HOST_AUDIT_EXCLUDED_ROOTS).some(root=>file.startsWith(root));
const fixture=(file:string)=>/\.test\.[cm]?[jt]s$|-fixture\.[cm]?[jt]s$/.test(file);
const inside=(root:string,path:string)=>{const part=relative(root,path);return !isAbsolute(part)&&part!=='..'&&!part.startsWith('..'+sep);};
const managerCommand=/(?:^|\/)(?:systemd-run|systemctl|busctl)$/;

function managerShellReads(file:string,source:string,shell:ReturnType<typeof shellCommands>,offset=0,generated=false):HostRead[]{
  return shell.commands.filter(command=>managerCommand.test(command.name)).map(command=>({
    file,line:offset+source.slice(0,command.start).split('\n').length,kind:'user-manager',
    source:source.slice(command.start,command.args.at(-1)?.end??command.end).replace(/\s+/g,' ').slice(0,240),generated,
  }));
}

export function inspectUserManagerCalls(facts:SourceFacts,offset=0,generated=false):HostRead[]{
  const {ast,file}=facts,reads:HostRead[]=[];
  const literal=(node:Node|undefined)=>{
    const value=node&&facts.resolve(node);
    return value&&ast.isStringLiteralLikeNode(value)?value.text:undefined;
  };
  for(const call of facts.calls){
    const called=facts.name(call.expression),value=literal(call.arguments[0]);
    if(value===undefined)continue;
    const line=offset+facts.line(call.pos);
    if(/^(?:child_process\.)?(?:spawn|spawnSync|execFile|execFileSync)$|^process\.execve$|(?:^|\.)(?:spawnTest|activeCommand|compileActive)$/.test(called)
      &&managerCommand.test(value))reads.push({file,line,kind:'user-manager',source:facts.code(call).replace(/\s+/g,' ').slice(0,240),generated});
    if(/^(?:child_process\.)?exec(?:Sync)?$/.test(called))
      reads.push(...managerShellReads(file,value,shellCommands(value),line-1,generated));
  }
  return reads;
}

function rawFlockProblems(facts:SourceFacts,offset=0):string[]{
  const owner='tooling/differential/file-lock.ts';
  if(facts.file===owner)return [];
  const {ast}=facts;
  const flock=/(?:^|\/)flock$/;
  return facts.calls.flatMap(call=>{
    const arg=call.arguments[0];
    if(!arg)return [];
    const called=facts.name(call.expression).replace(/^child_process\.default\./,'child_process.');
    let command=facts.resolve(arg);
    const probe=/(?:^|\.)infrastructureProbe$/.test(called);
    if(probe&&ast.isObjectLiteralExpression(command)){
      const property=command.properties.find(row=>ast.isPropertyAssignment(row)
        &&(ast.isIdentifier(row.name)||ast.isStringLiteralLikeNode(row.name))&&row.name.text==='command');
      if(property&&ast.isPropertyAssignment(property))command=facts.resolve(property.initializer);
    }
    if(!ast.isStringLiteralLikeNode(command))return [];
    const raw=probe||/^(?:child_process\.)?(?:spawn|spawnSync|execFile|execFileSync)$|^process\.execve$|(?:^|\.)(?:spawnTest|activeCommand|compileActive)$/.test(called)
      ?flock.test(command.text)
      :/^(?:child_process\.)?exec(?:Sync)?$/.test(called)&&shellCommands(command.text).commands.some(entry=>flock.test(entry.name));
    return raw?[`${facts.file}:${offset+facts.line(call.expression.end)}: raw flock launch outside ${owner}`]:[];
  });
}

/** Production reclamation must inspect the full unit population. */
export function unitOwnershipScopeProblems(facts:SourceFacts):string[]{
  if(fixture(facts.file))return [];
  return facts.calls.filter(call=>{
    const name=facts.ambientName(call.expression);
    return (name==='assertNoUnitUsers'&&facts.file==='tooling/gate/disk-reclamation.ts'
      ||/(?:^|\/)disk-reclamation\.ts\.assertNoUnitUsers$/.test(name))&&call.arguments.length!==1;
  }).map(call=>`${facts.file}:${facts.line(call.pos)}: production unit ownership must inspect every non-inactive unit`);
}

export function dependencyCacheProblems(facts:SourceFacts,offset=0):string[]{
  if(!/\.test\.[cm]?[jt]s$/.test(facts.file))return [];
  const {ast}=facts;
  return facts.calls.flatMap(call=>{
    const accessor=/(?:^|\/)dependency-inputs\.ts\.(dependencyCache|installationCatalogPath|installationIdentityPath)$/.exec(facts.name(call.expression))?.[1];
    if(!accessor)return [];
    const arg=call.arguments[accessor==='dependencyCache'?1:2],env=arg&&facts.resolve(arg);
    if(env&&!['undefined','process.env'].includes(facts.ambientName(env))&&!ast.isObjectLiteralExpression(env)
      &&!ast.isArrayLiteralExpression(env)&&!ast.isLiteralExpression(env)
      &&![ast.SyntaxKind.NullKeyword,ast.SyntaxKind.TrueKeyword,ast.SyntaxKind.FalseKeyword,ast.SyntaxKind.VoidExpression].includes(env.kind))return [];
    return [`${facts.file}:${offset+facts.line(call.pos)}: ${accessor} requires a privateDependencyCache environment in tooling tests`];
  });
}

/** Accepted-main descriptors are opaque. A const alias preserves that fact;
 * the only consuming expressions are this owner's show/grep/files/within/listing/matches methods. */
export function acceptedRevisionDataProblems(facts:SourceFacts):string[]{
  const ast=facts.ast,problems:string[]=[];
  const owner=(node:Node,member:string)=>{
    const match=/^(\.{1,2}\/.*)\.([^.]*)$/.exec(facts.name(node));
    if(!match||match[2]!==member)return false;
    const path=relative('.',join(dirname(facts.file),match[1]!)).split(sep).join('/');
    return path==='tooling/gate/accepted-revision-data.ts';
  };
  const descriptors=new Set(facts.calls.filter(call=>facts.readerFactory(call.expression)?.name==='acceptedRevisionData'));
  for(const call of facts.calls)if(/\.acceptedRevisionData$/.test(facts.name(call.expression))&&!descriptors.has(call))
    problems.push(`${facts.file}:${facts.line(call.pos)}: acceptedRevisionData must come from tooling/gate/accepted-revision-data.ts`);
  const constant=(node:Node)=>{
    const list=facts.parents.get(node),statement=list&&facts.parents.get(list);
    return !!list&&ast.isVariableDeclarationList(list)&&(list.flags&ast.NodeFlags.Const)!==0
      &&!(statement&&ast.isVariableStatement(statement)&&statement.modifiers?.some(mod=>mod.kind===ast.SyntaxKind.ExportKeyword));
  };
  for(const node of facts.nodes){
    if(!ast.isIdentifier(node)&&!ast.isCallExpression(node))continue;
    const value=facts.resolve(node);
    if(!ast.isCallExpression(value)||!descriptors.has(value))continue;
    const parent=facts.parents.get(node);
    if(parent&&ast.isVariableDeclaration(parent)&&parent.name===node)continue;
    if(parent&&ast.isVariableDeclaration(parent)&&parent.initializer===node&&constant(parent))continue;
    // Parentheses and type assertions retain the same value; inspect their
    // enclosing use rather than treating the wrapper as an escape.
    let use:Node=node,consumer=parent;
    while(consumer&&(ast.isParenthesizedExpression(consumer)||ast.isAsExpression(consumer)||ast.isNonNullExpression(consumer)||ast.isSatisfiesExpression(consumer))){
      use=consumer;consumer=facts.parents.get(consumer);
    }
    if(consumer&&ast.isCallExpression(consumer)&&consumer.arguments[0]===use&&ast.isPropertyAccessExpression(consumer.expression)
      &&['show','grep','files','within','listing','matches'].includes(consumer.expression.name.text)){
      const receiver=facts.resolve(consumer.expression.expression);
      if(ast.isCallExpression(receiver)&&owner(receiver.expression,'acceptedRevision')&&receiver.arguments.length===1)continue;
      const binding=facts.binding(receiver),parameter=binding?.kind==='parameter'&&facts.parents.get(binding.value);
      if(parameter&&ast.isParameterDeclaration(parameter)&&parameter.type&&ast.isTypeReferenceNode(parameter.type)
        &&owner(parameter.type.typeName,'AcceptedRevision'))continue;
    }
    problems.push(`${facts.file}:${facts.line(node.pos)}: acceptedRevisionData may only be consumed by acceptedRevision(repo).show/grep/files/within/listing/matches: ${facts.code(node)}`);
  }
  return problems;
}

/** Resolve aliases before classifying calls, including require/destructuring.
 * Embedded scripts are parsed as code too, with interpolation holes retained.
 * A path literal is conservatively a kernel read even when it is only data. */
export function inspectHostSource(file:string,source:string,shared?:import('typescript/sync').API,inspectRoot?:(file:string,source:string,root:SourceFacts,generated:GeneratedSourceFacts)=>void,rootFacts?:SourceFacts,inspectGenerated?:(facts:SourceFacts,offset:number,argv?:readonly string[])=>void):{reads:HostRead[];references:string[];cgroupReads:CgroupRead[];processStatPaths:ProcessStatPath[]} {
  const require=createRequire(import.meta.url);
  const {API}=require('typescript/sync') as typeof import('typescript/sync');
  const ast=sourceSyntax();
  const api=shared??new API(),generatedSources=new GeneratedSourceFacts(api,file),reads:HostRead[]=[],references=new Set<string>();
  const cgroupReads:CgroupRead[]=[],processStatPaths:ProcessStatPath[]=[],test=fixture(file);
  function parse(text:string,offset=0,generated=false,depth=0,borrowed?:SourceFacts):void {
    const lease=!borrowed&&!generated?api.createSourceFile(file,text):undefined;
    const facts=borrowed??(generated?generatedSources.get(text):new SourceFacts(file,text,lease!.sourceFile));
    const code=(node:Node)=>facts.code(node),name=(node:Node)=>facts.ambientName(node);
    // This audit's mutation inputs are inspected source data, never launched.
    if(!(generated&&file==='tooling/gate/test-host-audit.test.ts'))cgroupReads.push(...inspectCgroupReads(facts).map(row=>({...row,line:row.line+offset})));
    processStatPaths.push(...inspectProcessStatPaths(facts).map(row=>({...row,line:row.line+offset})));
    for(const declaration of facts.imports)if(ast.isStringLiteralLikeNode(declaration.moduleSpecifier))references.add(declaration.moduleSpecifier.text);
    const add=(kind:HostReadKind,node:Node)=>reads.push({file,line:offset+facts.line(node.pos),kind,source:code(node).replace(/\s+/g,' ').slice(0,240),generated});
    const literal=(value:string,node:Node):void=>{
      if(/^\/(?:proc(?:\/|$)|sys\/fs\/cgroup)/.test(value))add('kernel',node);
      if(/^(?:\.\.?\/|tooling\/|runtime\/)/.test(value)&&/\.(?:[cm]?[jt]s|sh)$/.test(value))references.add(value);
      // Parse code strings, not arbitrary prose mentioning an API.
      if(depth<3&&/(?:\b(?:import|export)\b|\b(?:process|performance|Date)\.|\bDate\(|\btimeoutMs\b|\brequire\s*\(|\bfrom\s*['"]node:|\bstatfs|\/proc\/|\/sys\/fs\/cgroup)/.test(value)&&/[;{}=()]|\n/.test(value))parse(value,offset+facts.line(node.pos)-1,true,depth+1);
    };
    const candidates=facts.ofKinds(ast.SyntaxKind.CallExpression,ast.SyntaxKind.SpreadAssignment,ast.SyntaxKind.PropertyAssignment,
      ast.SyntaxKind.StringLiteral,ast.SyntaxKind.NoSubstitutionTemplateLiteral,ast.SyntaxKind.TemplateExpression,
      ast.SyntaxKind.NewExpression,ast.SyntaxKind.ShorthandPropertyAssignment,ast.SyntaxKind.ObjectLiteralExpression);
    const property=(node:Node)=>ast.isIdentifier(node)||ast.isStringLiteralLikeNode(node)?node.text:undefined;
    // The one shared hang guard (test-wait.ts) is no deadline of a test's own.
    const shared=(node:Node)=>/(?:^|\.)TEST_HANG_MS$/.test(facts.name(node));
    const live=(node:Node)=>{const value=facts.unwrap(node);return ast.isStringLiteralLikeNode(value)&&value.text==='live';};
    const visit=(node:Node):void=>{
      if(ast.isCallExpression(node)){
        const called=name(node.expression);
        if(/^(?:fs|fs\/promises)(?:\.promises)?\.statfs(?:Sync)?$/.test(called))add('disk',node);
        if(/^os\.(?:cpus|availableParallelism|loadavg|freemem|totalmem)$/.test(called))add('machine',node);
        if(/^(?:performance|Date)\.now$|^process\.(?:hrtime|cpuUsage|resourceUsage|uptime)(?:\.bigint)?$/.test(called))add('clock',node);
        if(called==='Object.assign'&&node.arguments.slice(1).some(arg=>name(arg)==='process.env'))add('environment',node);
        if(['import','require'].includes(called)&&node.arguments[0]&&ast.isStringLiteralLikeNode(node.arguments[0]))references.add(node.arguments[0].text);
        if(called==='Date'&&!node.arguments.length)add('date',node);
        if(test&&(/(?:^|\.)hangDeadline$/.test(called)&&!(node.arguments[0]&&shared(node.arguments[0]))||called==='AbortSignal.timeout'))add('deadline',node);
      }
      if(ast.isNewExpression(node)&&name(node.expression)==='Date'&&!node.arguments?.length)add('date',node);
      if(test&&(ast.isPropertyAssignment(node)&&property(node.name)==='timeoutMs'&&!shared(node.initializer)
        ||ast.isShorthandPropertyAssignment(node)&&property(node.name)==='timeoutMs'))add('deadline',node);
      if(test&&ast.isObjectLiteralExpression(node)&&node.properties.some(row=>ast.isPropertyAssignment(row)&&property(row.name)==='kind'&&live(row.initializer)))
        add('live-observation',node);
      if(ast.isSpreadAssignment(node)&&name(node.expression)==='process.env')add('environment',node);
      if(ast.isPropertyAssignment(node)&&code(node.name)==='env'&&name(node.initializer)==='process.env')add('environment',node);
      if(ast.isStringLiteralLikeNode(node))literal(node.text,node);
      if(ast.isTemplateExpression(node))literal(node.head.text+node.templateSpans.map(span=>'__fixture_expression'+span.literal.text).join(''),node);
    };
    try{if(!generated)inspectRoot?.(file,text,facts,generatedSources);for(const node of candidates)visit(node);}finally{lease?.dispose();}
  }
  try {
    if(file.endsWith('.sh')){
      const shell=rootFacts?.shell??shellCommands(source);
      for(const command of shell.commands)if(/(?:^|\/)(?:nproc|free|df|vmstat)$/.test(command.name))
        reads.push({file,line:source.slice(0,command.start).split('\n').length,kind:'kernel',source:command.name,generated:false});
      let offset=0;
      for(const [index,line] of source.split('\n').entries()){
        const start=offset;offset+=line.length+1;
        if(line.trim().startsWith('#')||shell.data.some(range=>start>=range.start&&start<range.end))continue;
        for(const match of line.matchAll(/(?:\/proc(?:\/[\w${}/.-]*)?|\/sys\/fs\/cgroup[\w${}/.-]*)/g))reads.push({file,line:index+1,kind:'kernel',source:match[0],generated:false});
        for(const match of line.matchAll(/(?:tooling|runtime)\/[\w./-]+\.(?:[cm]?[jt]s|sh)\b/g))references.add(match[0]);
      }
      // Shell heredocs and node -e payloads are code, including their aliases.
      parse(source,0,true,0,rootFacts);
      for(const invocation of shellNodeInvocations(shell,source))if(invocation.code){
        const code=invocation.code;
        inspectGenerated?.(generatedSources.get(code.value),source.slice(0,code.start).split('\n').length-1,invocation.arguments.map(word=>word.value));
      }
    } else if(file.endsWith('.rs')) {
      // Rust test fixtures must ask the TypeScript fixture owner for the packet.
      for(const [index,line] of source.split('\n').entries())if(/\.env\s*\(\s*"NTS_(?:MEMINFO|VMSTAT|HOST_OBSERVATIONS)"/.test(line))reads.push({file,line:index+1,kind:'fixture-constructor',source:line.trim(),generated:false});
    } else parse(source,0,false,0,rootFacts);
    return {reads,references:[...references],cgroupReads,processStatPaths};
  } finally {generatedSources.close();if(!shared)api.close();}
}

type ReadOwners=Readonly<Record<string,{kinds:readonly HostReadKind[];generatedKinds?:readonly HostReadKind[]}>>;
const owns=(owners:ReadOwners,read:HostRead)=>owners[read.file]?.kinds.includes(read.kind)||read.generated&&owners[read.file]?.generatedKinds?.includes(read.kind)
  ||KERNEL_WIRING_TESTS[read.file]?.kinds.includes(read.kind as Exclude<LiveFormKind,'date'>);

export function hostReadProblems(reads:readonly HostRead[],debt:HostDebt,owners:ReadOwners=HOST_READ_OWNERS):string[] {
  const problems:string[]=[],counts:HostDebt={};
  for(const read of reads){
    if(owns(owners,read))continue;
    if(read.kind==='environment'&&fixture(read.file)||read.kind==='fixture-constructor'){
      problems.push(`${read.file}:${read.line}: forbidden ${read.kind}: ${read.source}`);continue;
    }
    const row=counts[read.file]??={};row[read.kind]=(row[read.kind]??0)+1;
    if(row[read.kind]!>(debt[read.file]?.[read.kind]??0))problems.push(`${read.file}:${read.line}: ${read.kind}`
      +(liveForm(read.kind)&&fixture(read.file)?` in a test outside a kernel-wiring opt-in: ${read.source}`:` read outside its owner: ${read.source}`)
      +(liveForm(read.kind)?`; ${LIVE_FORM_REMEDY[read.kind]}`:''));
  }
  return problems;
}

const LIVE_FORM_REMEDY:Record<LiveFormKind,string>={
  date:'take the date from the owned wallClock (hostObservations(env).wallNow()) or a fixed fixture value',
  deadline:'wait on the real event under the shared TEST_HANG_MS guard; a wall bound reports a hang, never a verdict',
  'live-observation':'supply the observation through ownMemory, or name the kernel-wiring control in KERNEL_WIRING_TESTS',
};

/** A kernel-wiring opt-in is a test file that still uses every form it names. */
export function kernelWiringProblems(reads:readonly HostRead[],wiring=KERNEL_WIRING_TESTS):string[]{
  return Object.entries(wiring).flatMap(([file,entry])=>[
    ...(fixture(file)&&entry.reason.trim()?[]:[`${file}: a kernel-wiring opt-in names a test file and why the kernel is its subject`]),
    ...entry.kinds.filter(kind=>!reads.some(read=>read.file===file&&read.kind===kind)).map(kind=>`${file}: stale kernel-wiring opt-in: it uses no ${kind}`),
  ]);
}

/** A debt file accepted on main may only shrink, file by file and kind by kind. */
export function debtShrinkProblems(label:string,current:HostDebt,accepted:HostDebt):string[]{
  return Object.entries(current).flatMap(([file,row])=>Object.entries(row).flatMap(([kind,count])=>
    !Number.isSafeInteger(count)||count!<1?[`${file}: invalid ${label} debt for ${kind}`]
      :count!>(accepted[file]?.[kind as HostReadKind]??0)?[`${file}: ${label} debt for ${kind} may only shrink`]:[]));
}

/** The tool can publish only improvements; a raised count never becomes a baseline. */
export function recordHostDebt(path:string,reads:readonly HostRead[],debt:HostDebt):void {
  const problems=hostReadProblems(reads,debt);
  if(problems.length)throw new Error(problems.join('\n'));
  writeHostDebt(path,hostDebtCounts(reads));
}

/** Each file's reads outside their owners, by kind: what a debt file records. */
export function hostDebtCounts(reads:readonly HostRead[]):HostDebt{
  const next:HostDebt={};
  for(const read of reads){
    if(owns(HOST_READ_OWNERS,read))continue;
    const row=next[read.file]??={};row[read.kind]=(row[read.kind]??0)+1;
  }
  return next;
}

function writeHostDebt(path:string,debt:HostDebt):void{
  const pending=path+'.'+process.pid;
  writeFileSync(pending,JSON.stringify(Object.fromEntries(Object.entries(debt).sort()),null,2)+'\n');renameSync(pending,path);
}

export function userManagerDebtProblems(current:HostDebt,accepted:HostDebt):string[]{
  return Object.entries(current).flatMap(([file,row])=>{
    const count=row['user-manager'];
    if(!Number.isSafeInteger(count)||count!<1||Object.keys(row).length!==1)return [`${file}: invalid user-manager spawn debt`];
    return count!>(accepted[file]?.['user-manager']??0)?[`${file}: user-manager spawn debt may only shrink`]:[];
  });
}

export function auditTestHost(root:string,debt?:HostDebt,gitDebt?:GitDebt){
  const {API}=createRequire(import.meta.url)('typescript/sync') as typeof import('typescript/sync');
  const declarations=new Map<string,ModuleDeclarations>();
  const api=new API(),sources=new Map<string,ReturnType<typeof inspectHostSource>>(),moduleFacts=new Map<string,ModuleAsyncFacts>(),publications:RecordPublication[]=[],copies:FixtureCopy[]=[],testProfiles:string[]=[];
  const gitInvocations:GitInvocation[]=[],python:{file:string;source:string}[]=[],signals:string[]=[],managerReads:HostRead[]=[];
  const oracleEntries=new Map<string,OracleEntryFacts>(),oracleShells:{file:string;source:string;shell:ReturnType<typeof shellCommands>}[]=[];
  const inspect=(file:string,source:string,node:SourceFacts,generated:GeneratedSourceFacts)=>{if(file.startsWith('tooling/')&&/\.[cm]?[jt]s$/.test(file)){
    oracleEntries.set(file,oracleEntryFacts(node));
    declarations.set(file,node.moduleDeclarations());
    signals.push(...inspectCommandSignals(node));
    signals.push(...inspectSignalSends(node));
    signals.push(...inspectCommandForwarders(node));
    signals.push(...rawFlockProblems(node));
    signals.push(...unitOwnershipScopeProblems(node));
    signals.push(...dependencyCacheProblems(node));
    signals.push(...acceptedRevisionDataProblems(node));
    signals.push(...movedEnvironmentImportProblems(node));
    gitInvocations.push(...inspectGitInvocations(node));
    managerReads.push(...inspectUserManagerCalls(node));
    testProfiles.push(...inspectCargoTestCalls(file,source,node));
    testProfiles.push(...inspectCargoCalls(file,source,node));
    moduleFacts.set(file,inspectModuleAsync(root,file,source,node));
    copies.push(...inspectFixtureCopies(root,file,source,node));
    publications.push(...inspectRecordPublications(file,source,api,node,
      (text,tree,offset)=>{testProfiles.push(...inspectCargoTestCalls(file,text,tree,offset),...inspectCargoCalls(file,text,tree,offset));gitInvocations.push(...inspectGitInvocations(tree,offset));signals.push(...inspectSignalSends(tree,offset),...inspectCommandForwarders(tree,offset),...movedEnvironmentImportProblems(tree,[],offset),...dependencyCacheProblems(tree,offset),...rawFlockProblems(tree,offset));managerReads.push(...inspectUserManagerCalls(tree,offset,true));},generated));
    gitInvocations.push(...inspectGeneratedGitShells(generated.shells));
    for(const row of generated.shells){managerReads.push(...managerShellReads(row.file,row.source,row.shell,row.offset,true));signals.push(...inspectShellSignalSends(row.file,row.source,row.shell,row.offset));}
  }};
  try {
  const inputs:string[]=[];
  const visit=(directory:string,rustOnly=false):void=>{
    for(const entry of readdirSync(join(root,directory),{withFileTypes:true})){
      if(entry.name==='node_modules')continue;
      const file=directory+'/'+entry.name;
      if(entry.isDirectory())visit(file,rustOnly);
      else if(entry.isFile()&&!rustOnly&&file.endsWith('.py'))python.push({file,source:readFileSync(join(root,file),'utf8')});
      else if(entry.isFile()&&(rustOnly?/\.rs$/.test(file):/\.(?:[cm]?[jt]s|sh|rs)$/.test(file))){
        if(file.endsWith('.rs'))sources.set(file,inspectHostSource(file,readFileSync(join(root,file),'utf8'),api));
        else inputs.push(file);
      }
    }
  };visit('tooling');visit('compiler',true);visit('runtime',true);
  function *sourceInputs():Iterable<SourceInput>{for(const file of inputs)yield {file,source:readFileSync(join(root,file),'utf8'),...(file.endsWith('.sh')?{parseFile:file+'.generated.ts'}:{})};}
  inspectSourceBatches(api,sourceInputs(),facts=>{
    signals.push(...rankSliceWriterProblems(facts.file,facts.source),...slicePlacementProblems(facts.file,facts.source),...temporaryLaunchProblems(facts));
    if(facts.file.endsWith('.sh')){oracleShells.push({file:facts.file,source:facts.source,shell:facts.shell});testProfiles.push(...inspectShellCargoTests(facts.file,facts.source,facts.shell),...inspectShellCargoCalls(facts.file,facts.source,facts.shell));gitInvocations.push(...inspectShellGit(facts.file,facts.source,facts.shell));signals.push(...inspectShellSignalSends(facts.file,facts.source,facts.shell));}sources.set(facts.file,inspectHostSource(facts.file,facts.source,api,inspect,facts,(generated,offset,argv)=>{
    signals.push(...movedEnvironmentImportProblems(generated,argv,offset));
    signals.push(...inspectSignalSends(generated,offset));
    signals.push(...rawFlockProblems(generated,offset));
    managerReads.push(...inspectUserManagerCalls(generated,offset,true));
    const file=facts.file+'#node-'+offset,row=oracleEntryFacts(generated);oracleEntries.set(file,{...row,file,entry:true});
  }));});
  signals.push(...auditOracleEntries(oracleEntries,oracleShells).problems);
  gitInvocations.push(...inspectPythonGit(python));
  const reach=(file:string,seen:Set<string>):void=>{
    if(seen.has(file))return;seen.add(file);
    for(const reference of sources.get(file)?.references??[]){
      if(!reference.startsWith('.')&&!reference.startsWith('tooling/')&&!reference.startsWith('runtime/'))continue;
      const path=resolve(root,reference.startsWith('.')?dirname(file):'',reference);
      if(!inside(root,path))continue; // Generated scripts resolve relative to their fixture directory.
      const name=relative(root,path).split(sep).join('/');
      if(excluded(name))continue;
      if(!sources.has(name)&&existsSync(path)&&/\.[cm]?[jt]s$/.test(name))sources.set(name,inspectHostSource(name,readFileSync(path,'utf8'),api));
      if(sources.has(name))reach(name,seen);
    }
  };
  const closures=[...sources.keys()].filter(file=>/\.test\.[cm]?[jt]s$/.test(file)).sort().map(entry=>{
    const members=new Set<string>();reach(entry,members);return {entry,modules:[...members].sort()};
  });
  const reached=new Set(closures.flatMap(row=>row.modules));
  for(const {file,source,shell} of oracleShells)managerReads.push(...managerShellReads(file,source,shell));
  const cgroupReads=[...sources.values()].flatMap(row=>row.cgroupReads);
  const allowances=JSON.parse(readFileSync(CGROUP_ALLOWANCES,'utf8')) as CgroupReadAllowance[];
  const managerDebt=debt??JSON.parse(readFileSync(MANAGER_DEBT,'utf8')) as HostDebt;
  const liveDebt=debt??(existsSync(LIVE_DEBT)?JSON.parse(readFileSync(LIVE_DEBT,'utf8')) as HostDebt:undefined);
  // Accepted main without the live-form debt file is the one state that seeds it.
  let liveSeedable=false;
  let accepted:CgroupReadAllowance[]|undefined;
  if(!debt){
    const revision=acceptedRevision(root);
    if('error' in revision)signals.push('cgroup read ratchet: '+revision.error);
    else {
      const content=revision.show(ACCEPTED_CGROUP_ALLOWANCES);
      if(typeof content==='string')accepted=JSON.parse(content) as CgroupReadAllowance[];
      else if(!content.error.includes('does not exist in')&&!content.error.includes('exists on disk, but not in'))signals.push('cgroup read ratchet: '+content.error);
      const previous=revision.show(ACCEPTED_MANAGER_DEBT);
      if(typeof previous==='string')signals.push(...userManagerDebtProblems(managerDebt,JSON.parse(previous) as HostDebt));
      else if(!previous.error.includes('does not exist in')&&!previous.error.includes('exists on disk, but not in'))signals.push('user-manager spawn ratchet: '+previous.error);
      const live=revision.show(ACCEPTED_LIVE_DEBT);
      if(typeof live==='string'){
        if(liveDebt)signals.push(...debtShrinkProblems('test live-form',liveDebt,JSON.parse(live) as HostDebt));
        else signals.push('tooling/gate/test-live-debt.json: missing, while accepted main ratchets it');
      }else if(live.error.includes('does not exist in')||live.error.includes('exists on disk, but not in'))liveSeedable=true;
      else signals.push('test live-form ratchet: '+live.error);
    }
  }
  signals.push(...cgroupReadProblems(cgroupReads,allowances,accepted));
  signals.push(...processStatPathProblems([...sources.values()].flatMap(row=>row.processStatPaths)));
  const reads=[...sources.entries()].flatMap(([file,row])=>file.startsWith('tooling/')&&(reached.has(file)||fixture(file))||file.endsWith('.rs')?row.reads:[]);
  reads.push(...managerReads.filter(row=>reached.has(row.file)||fixture(row.file)));
  const gitCeiling=gitDebt??(debt?EMPTY_GIT_DEBT:parseGitDebt(JSON.parse(readFileSync(join(root,GIT_DEBT_FILE),'utf8'))));
  if(!debt)signals.push(...kernelWiringProblems(reads));
  return {files:sources.size,closures,reads,publications,gitInvocations,liveSeedable,problems:[...signals,...testProfiles,...publications.map(row=>`${row.file}:${row.line}: generated JSON publisher must use durableRecord: ${row.source}`),
    ...hostReadProblems(reads.filter(row=>row.kind!=='user-manager'&&!liveForm(row.kind)),debt??JSON.parse(readFileSync(join(root,HOST_DEBT),'utf8')) as HostDebt),
    ...hostReadProblems(reads.filter(row=>liveForm(row.kind)),liveDebt??{}),
    ...hostReadProblems(reads.filter(row=>row.kind==='user-manager'),managerDebt),
    ...auditModuleAsync(root,moduleFacts,declarations).problems,...fixtureCopyProblems(root,copies),...gitInvocationProblems(gitInvocations,gitCeiling)]};
  } finally {api.close();}
}
if(process.argv[1]&&pathToFileURL(resolve(process.argv[1])).href===import.meta.url){
  const root=fileURLToPath(new URL('../..',import.meta.url)),record=process.argv.includes('--record');
  let result=auditTestHost(root);
  if(record&&result.liveSeedable){
    // The first record of a new ratchet writes what is there; accepted main then only lets it shrink.
    writeHostDebt(fileURLToPath(LIVE_DEBT),hostDebtCounts(result.reads.filter(row=>liveForm(row.kind))));
    result=auditTestHost(root);
  }
  if(record&&!result.problems.length){
    recordHostDebt(join(root,HOST_DEBT),result.reads.filter(row=>row.kind!=='user-manager'&&!liveForm(row.kind)),JSON.parse(readFileSync(join(root,HOST_DEBT),'utf8')) as HostDebt);
    recordHostDebt(fileURLToPath(LIVE_DEBT),result.reads.filter(row=>liveForm(row.kind)),JSON.parse(readFileSync(LIVE_DEBT,'utf8')) as HostDebt);
    recordHostDebt(fileURLToPath(MANAGER_DEBT),result.reads.filter(row=>row.kind==='user-manager'),JSON.parse(readFileSync(MANAGER_DEBT,'utf8')) as HostDebt);
  }
  if(process.argv.includes('--json'))console.log(JSON.stringify(result,null,2));
  else if(result.problems.length)console.error(result.problems.join('\n'));
  else console.log(`test host ownership: ${result.files} sources, ${result.closures.length} entry closures, ${result.reads.length} reads checked`);
  process.exitCode=result.problems.length?1:0;
}
