// Which of node's answers to the program corpus one machine keeps between its
// own runs, and which runs may take them (docs/workflow.md, "Kept program
// answers"). The store and its checks are kept-answers.ts's.
import {readFileSync} from 'node:fs';
import {join,sep} from 'node:path';
import {fileInput} from '../gate/reader-inputs/main.ts';
import type {Priority} from '../gate/ranks.ts';
import {openKeptAnswers,questionOf,runNames,sealedRun} from './kept-answers.ts';
import {measured,resultHash,type ProgramAnswer,type ProgramCapture} from './oracle-results.ts';
import {oracleRecipeIdentity} from './oracle-runtime.ts';
import {REPOSITORY} from './oracle-services.ts';
import type {ProgramOracleTask} from './program-oracles.ts';

/** How the gate's runner tells the producer whose answers a run may use, and which steps read them. */
export const PROGRAM_ANSWERS='NTS_PROGRAM_ANSWERS';
/** The producer's report for the runner's summary, beside its answers: whose they were, and which kept ones were wrong. */
export const PROGRAM_ANSWERS_REPORT='answers.json';
export type ProgramAnswersReport={taken:number;measured:number;compared:number;differed:string[];rule:string};
export type ProgramAnswersRule={take:true;steps:string[]}|{take:false;why:string};
/** A run someone starts to check a change may take kept answers. One whose
 * verdict others rely on asks node itself, and says by which rule. */
export function programAnswersRule(run:{canonical:boolean;rank:Priority;recordsTimes:boolean;steps:string[]}):ProgramAnswersRule{
  if(run.rank!=='agent')return {take:false,why:`a run at the ${run.rank} rank decides what lands or what is verified`};
  if(run.recordsTimes)return {take:false,why:'a run that records step times measures the whole step'};
  if(run.canonical)return {take:false,why:'a canonical run is evidence; one that names its steps or its compiler is not'};
  return {take:true,steps:run.steps};
}
export function programAnswersRuleFrom(env:NodeJS.ProcessEnv=process.env):ProgramAnswersRule{
  const raw=env[PROGRAM_ANSWERS];
  return raw?JSON.parse(raw) as ProgramAnswersRule:{take:false,why:'the gate\'s runner did not start it'};
}

// What asks node beside the oracle's own recipe: the worker, the outcome
// fixtures' project and runner, and the producer. The supervisor inside the
// compiler's build names itself in each plan (program-planner.ts).
const HARNESS=[
  fileInput(new URL('./program-oracles.ts',import.meta.url)),fileInput(new URL('./program-oracle-worker.ts',import.meta.url)),
  fileInput(new URL('./program-planner.ts',import.meta.url)),fileInput(new URL('./program-kept-answers.ts',import.meta.url)),
  fileInput(new URL('./kept-answers.ts',import.meta.url)),fileInput(new URL('./oracle-result-capture.ts',import.meta.url)),
  fileInput(new URL('../conformance/outcomes-oracle.ts',import.meta.url)),fileInput(new URL('../conformance/outcomes-project.ts',import.meta.url)),
  fileInput(new URL('../conformance/output-prefix.ts',import.meta.url)),
];
function identity():string{
  // The installer's own version is no part of an answer: a package a program
  // reads is a fact of that answer, file by file.
  const {dependencyRecipeSha256:_installer,...recipe}=oracleRecipeIdentity();
  return questionOf(recipe,HARNESS.map(file=>resultHash(readFileSync(file))));
}

/** What a program's source says when its answer may come from the clock, from
 * chance, from the machine or the network, or from when a timer or the
 * collector runs. It is read as text, so a word in a comment counts too. */
export const READS_THE_HOST=new RegExp([
  /\b(?:Date|Temporal|performance|crypto|Intl|WeakRef|FinalizationRegistry|WebSocket|EventSource|XMLHttpRequest)\b/,
  /\bprocess\s*[.[]/,/\brandom\b/,/\bfetch\b/,/\btoLocale\w*/,/\bset(?:Timeout|Interval|Immediate)\b/,
  /["'`]node:/,/\b(?:from|import|require)\s*\(?\s*["'`](?:child_process|cluster|crypto|dgram|dns|fs|http|http2|https|inspector|module|net|os|perf_hooks|process|timers|tls|v8|vm|worker_threads)\b/,
].map(pattern=>pattern.source).join('|'));
const isSource=(path:string)=>/\.[cm]?[jt]sx?$/.test(path)&&!/\.d\.[cm]?ts$/.test(path);
// What a program runs behind is this repository's tooling, which no program
// wrote: an outcome fixture's preload, and the prefix before its main.ts, both
// report through `process` (outcomes-project.ts). Their text is still a fact.
const TOOLING=join(REPOSITORY,'tooling')+sep;
const OUTCOME_PREFIX=readFileSync(fileInput(new URL('../conformance/outcomes-harness.ts',import.meta.url)),'utf8');
function mayReadHost(path:string):boolean{
  if(!isSource(path)||path.startsWith(TOOLING))return false;
  const text=readFileSync(path,'utf8');
  return READS_THE_HOST.test(text.startsWith(OUTCOME_PREFIX)?text.slice(OUTCOME_PREFIX.length):text);
}

type Budget=Extract<ProgramAnswer,{kind:'budget'}>['budget'];
/** An answer without what only its own run can use. A budget is no answer, and
 * is kept as what it is: node passed this bound on this question. The bound is
 * in the store's identity, so another bound asks node again. */
type Kept={kind:'budget';budget:Omit<Budget,'reason'>}|{kind:'calls';count:number;rows:string[]}|{kind:'program';stdout:string;exitCode:number}|Extract<ProgramAnswer,{kind:'observation'}>['observation']&{kind:'observation'};
export const NOT_KEPT={
  output:'printed beside its calls, which a backend may ask node to print again',
  host:'it, or a package installed beside it, may read the clock, chance, a timer or the machine',place:'names the folder it ran in',question:'no plan, or a planner that does not name its supervisor',
} as const;
export type NotKept=keyof typeof NOT_KEPT;

function portable(answer:ProgramAnswer):Kept|NotKept{
  if(answer.kind==='budget'){const {reason:_run,...budget}=answer.budget;return {kind:'budget',budget};}
  if(answer.kind==='observation')return {kind:'observation',...answer.observation};
  if(answer.kind==='program')return {kind:'program',stdout:Buffer.from(answer.stdout).toString('latin1'),exitCode:answer.exitCode};
  return answer.stdout.length||answer.stderr.length?'output':{kind:'calls',count:answer.count,rows:answer.rows};
}
function rebuilt(kept:Kept,task:ProgramOracleTask,driverSha256:string|undefined):ProgramAnswer{
  const own={version:1 as const,subject:task.subject,project:task.project,entry:task.entry};
  if(kept.kind==='observation'){const {kind,...observation}=kept;return {...own,kind,observation};}
  const planned={...own,driverSha256:driverSha256!};
  if(kept.kind==='budget')return {...planned,kind:'budget',budget:{...kept.budget,phase:kept.budget.phase as 'prepare'|'execute',reason:`${kept.budget.outcome} at the bound of ${kept.budget.bound}, kept from an earlier run`}};
  return kept.kind==='program'?{...planned,kind:'program',stdout:[...Buffer.from(kept.stdout,'latin1')],exitCode:kept.exitCode}
    :{...planned,kind:'calls',count:kept.count,rows:kept.rows,stdout:[],stderr:[]};
}

/** All that is asked of node about a program, beside the files it reads: the
 * same in any run and checkout. A population's plan is part of it. */
export const programQuestion=({mode,program,project,entry}:ProgramOracleTask,names:ReturnType<typeof runNames>,plan?:string):string=>
  questionOf(mode,program,names.path(project),names.path(entry),plan===undefined?null:names.text(plan));

/** What a program asks node in this run: its question, and the driver this compiler planned for it. */
export type Asked={question?:string;driverSha256?:string};
export function openKeptPrograms(directory:string){
  const at=sealedRun(),names=runNames({run:at.run,repository:REPOSITORY}),store=openKeptAnswers<Kept>(directory,{identity:identity(),...at,repository:REPOSITORY});
  return {
    has:store.has,save:store.save,
    /** What an observed program asks. A population's question comes with its plan (program-planner.ts). */
    asks:(task:ProgramOracleTask):Asked=>task.mode==='observation'?{question:programQuestion(task,names)}:{},
    take(task:ProgramOracleTask,{question,driverSha256}:Asked):{answer:ProgramAnswer;capture:ProgramCapture}|undefined{
      const kept=question===undefined?undefined:store.take(task.subject,question);
      if(!kept)return undefined;
      const answer=rebuilt(kept.answer,task,driverSha256);measured(answer);
      return {answer,capture:{observations:kept.observations,session:at.session}};
    },
    /** Whether a fresh answer is the kept one. A kept answer to another
     * question, or whose facts changed, says nothing of it, nor does a budget:
     * how much CPU a program takes depends on the core it ran on. */
    differs(task:ProgramOracleTask,{question}:Asked,fresh:ProgramAnswer):boolean|undefined{
      const kept=question===undefined?undefined:store.take(task.subject,question);
      if(!kept||kept.answer.kind==='budget'||fresh.kind==='budget')return undefined;
      return JSON.stringify(kept.answer)!==JSON.stringify(portable(fresh));
    },
    /** Keep a fresh answer, or say why it is measured every time. */
    keep(task:ProgramOracleTask,{question}:Asked,fresh:ProgramAnswer,capture:ProgramCapture,taskFile:string):NotKept|undefined{
      const observations=[...capture.observations,...capture.dependencyObservations??[]].filter(({path})=>path!==taskFile);
      const kept=question===undefined?'question':portable(fresh);
      const why=typeof kept==='string'?kept
        :kept.kind==='budget'&&(store.take(task.subject,question!)?.answer.kind??'budget')!=='budget'?undefined // An answer outlives a slower run.
        :observations.some(({kind,path,value})=>kind==='file'&&value!==null&&mayReadHost(path))?'host'
        :store.keep(task.subject,question!,kept,observations)?undefined:'place';
      if(why)store.forget(task.subject);
      return why;
    },
  };
}
