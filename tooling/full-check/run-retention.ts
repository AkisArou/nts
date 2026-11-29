// The hourly count owns whole full-check run folders. The sweep refreshes
// citations once per sweep and local ownership before each removal.
import {lstatSync,realpathSync} from 'node:fs';
import {basename,dirname,isAbsolute,join,relative,resolve,sep} from 'node:path';
import {acceptedRevision} from '../gate/accepted-revision-data.ts';
import {liveReclaimOwnership} from '../gate/disk-reclamation.ts';
import {hostObservations} from '../gate/host-observations.ts';
import {fullCheckRunCitations,readFullCheckRunCitations} from './keep.ts';
import {PARTS,heldCulpritSearch,readState,type Layout,type State} from './state.ts';

export type RunCitations = {
  records: readonly RegExp[];
  issues: readonly {number: number; paths: readonly RegExp[]}[];
};
export type RunRetention = {
  citations: () => RunCitations;
  references: () => ReadonlyMap<string,string>;
  assertUnused: (run: string) => void;
};

export function controllerRunReferences(state: State, runs: string): Map<string,string> {
  const references = new Map<string,string>();
  const keep = (path: string | undefined, why: string) => {
    if(path===undefined || path==='')return; // A skipped probe has no run.
    if(typeof path!=='string'||!isAbsolute(path))throw Error(`invalid controller run reference (${why})`);
    const part = relative(runs,path);
    if(part && part!=='..' && !part.startsWith('..'+sep) && !isAbsolute(part))references.set(part.split(sep)[0]!,why);
  };
  for(const part of PARTS){
    const {last_run,last_green,records} = state[part];
    keep(last_run?.run,`controller's last ${part} run`);
    keep(last_green?.run,`controller's last green ${part} run`);
    if(heldCulpritSearch(last_run))for(const probe of last_run.search.probe_runs??[])keep(probe,'controller\'s held culprit search');
    if(records && !records.settled){
      keep(records.run,`controller's ${part} records run`);
      keep(records.job?.outcome,`controller's ${part} records job`);
      keep(records.delta,`controller's ${part} records delta`);
    }
  }
  for(const culprit of state.culprits)keep(culprit.run,'controller\'s standing culprit');
  for(const probe of state.probes)keep(probe.run,'controller\'s cached culprit probe');
  if(state.searching){
    keep(state.searching.run,'controller\'s active culprit search');
    for(const probe of Object.values(state.searching.probes))keep(probe.run,'controller\'s active culprit probe');
  }
  keep(state.measurement?.job.outcome,'controller\'s active measurement');
  keep(state.measurement?.request.lastGreen?.run,'controller\'s measurement baseline');
  keep(state.benchmarks_due?.measuring?.run,'controller\'s active benchmark');
  keep(state.benchmarks_due?.measuring?.job?.outcome,'controller\'s benchmark job');
  if(state.bench?.record && !state.bench.settled)keep(state.bench.run,'controller\'s benchmark awaiting publication');
  return references;
}

const absent = (error: unknown) => (error as NodeJS.ErrnoException).code==='ENOENT';

type GhRead = (args: string[]) => string;
type Page<T> = {nodes:T[]; pageInfo:{hasNextPage:boolean;endCursor:string|null}};
type Comment = {body:string};
type OpenIssue = {number:number;body:string;comments:Page<Comment>};
const pageInfo = 'pageInfo { hasNextPage endCursor }';
const issueQuery = `query($owner:String!, $repo:String!, $cursor:String) {
  repository(owner:$owner,name:$repo) { issues(states:OPEN,first:50,after:$cursor) {
    ${pageInfo} nodes { number body comments(first:30) { ${pageInfo} nodes { body } } }
  } }
}`;
const commentQuery = `query($owner:String!, $repo:String!, $number:Int!, $cursor:String) {
  repository(owner:$owner,name:$repo) { issue(number:$number) {
    comments(first:100,after:$cursor) { ${pageInfo} nodes { body } }
  } }
}`;

function githubPages<T>(first: Page<T>, next: (cursor: string) => Page<T>): T[] {
  const nodes: T[] = [], cursors = new Set<string>();
  let page = first;
  for(;;){
    if(!Array.isArray(page?.nodes)||typeof page.pageInfo?.hasNextPage!=='boolean')throw Error('incomplete GitHub page');
    nodes.push(...page.nodes);
    if(!page.pageInfo.hasNextPage)return nodes;
    const cursor = page.pageInfo.endCursor;
    if(typeof cursor!=='string'||!cursor||cursors.has(cursor))throw Error('incomplete GitHub pagination');
    cursors.add(cursor);
    page = next(cursor);
  }
}

export function openIssueRunCitations(gh: GhRead): RunCitations['issues'] {
  const github = <T>(query: string, cursor?: string, number?: number): T => {
    const args = ['api','graphql','-f','query='+query,'-F','owner={owner}','-F','repo={repo}'];
    if(cursor!==undefined)args.push('-f','cursor='+cursor);
    if(number!==undefined)args.push('-F','number='+number);
    const response = JSON.parse(gh(args)) as {data?:{repository?:T};errors?:unknown};
    if(response.errors||!response.data?.repository)throw Error('incomplete GitHub response');
    return response.data.repository;
  };
  try{
    const issues = (cursor?: string) => github<{issues:Page<OpenIssue>}>(issueQuery,cursor).issues;
    return githubPages(issues(),issues).flatMap(issue=>{
      if(!Number.isSafeInteger(issue.number)||typeof issue.body!=='string')throw Error('invalid open issue');
      const comments = githubPages(issue.comments,cursor=>github<{issue:{comments:Page<Comment>}}>(commentQuery,cursor,issue.number).issue.comments);
      if(comments.some(comment=>typeof comment?.body!=='string'))throw Error(`invalid comment on #${issue.number}`);
      const paths = fullCheckRunCitations([issue.body,...comments.map(comment=>comment.body)].join('\n'));
      return paths.length?[{number:issue.number,paths}]:[];
    });
  }catch(error){throw Error(`open issue citations unavailable (${String(error)})`,{cause:error});}
}

export function liveRunRetention(repo: string, layout: Layout, gh: GhRead): RunRetention {
  return {
    citations: () => {
      const accepted = acceptedRevision(repo);
      const records = 'error' in accepted ? accepted : readFullCheckRunCitations(accepted);
      if('error' in records)throw Error('committed record citations unavailable ('+records.error+')');
      return {records,issues:openIssueRunCitations(gh)};
    },
    references: () => {
      try{return controllerRunReferences(readState(layout.state,true),layout.runs);}
      catch(error){throw Error(`controller run references unavailable (${String(error)})`,{cause:error});}
    },
    assertUnused: run => {
      liveReclaimOwnership(run,run);
      const disk = hostObservations().disk(run);
      if(!disk.mountIdentity || disk.mount===run || disk.mountIdentity.descendants.length)throw Error('unproved run mount boundary');
    },
  };
}

export function newestRun(runs: string): string | null {
  const latest = join(runs,'latest');
  let link;
  try{link=lstatSync(latest);}
  catch(error){if(absent(error))return null;throw error;}
  if(!link.isSymbolicLink())throw Error('latest is not a symbolic link');
  const target = realpathSync(latest);
  if(dirname(target)!==resolve(runs)||!lstatSync(target).isDirectory())throw Error('latest does not name a full-check run directory');
  return basename(target);
}
