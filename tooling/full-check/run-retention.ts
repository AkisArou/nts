// The hourly count owns whole full-check run folders. The sweep refreshes
// citations once per sweep and local ownership before each removal.
import {lstatSync,realpathSync} from 'node:fs';
import {basename,dirname,isAbsolute,join,relative,resolve,sep} from 'node:path';
import {acceptedRevision} from '../gate/accepted-revision-data.ts';
import {liveReclaimOwnership} from '../gate/disk-reclamation.ts';
import {hostObservations} from '../gate/host-observations.ts';
import {fullCheckRunCitations,readFullCheckRunCitations} from './keep.ts';
import type {OpenIssueText} from './open-issues.ts';
import {PARTS,heldCulpritSearch,readState,type Layout,type State} from './state.ts';

export type RunCitations = {
  records: readonly RegExp[];
  issues: readonly {number: number; paths: readonly RegExp[]}[];
};
export type RunRetention = {
  /** Committed record citations, and those of the open issues' texts it is given. */
  citations: (openIssues: () => readonly OpenIssueText[]) => RunCitations;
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
  keep(state.wide.last_completed?.run,"controller's last completed wide run");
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
  for(const row of state.withheld_records??[])for(const failure of row.failures)keep(failure.evidence,"controller's withheld oracle row");
  for(const probe of state.probes)keep(probe.run,'controller\'s cached culprit probe');
  for(const part of PARTS)for(const boundary of state[part].green_boundaries??[])keep(boundary.run,`controller's ${part} fix-forward boundary`);
  for(let search=state.searching;search;search=search.displaced){
    keep(search.run,'controller\'s active culprit search');
    for(const probe of Object.values(search.probes))keep(probe.run,'controller\'s active culprit probe');
  }
  keep(state.measurement?.job.outcome,'controller\'s active measurement');
  keep(state.measurement?.request.lastGreen?.run,'controller\'s measurement baseline');
  keep(state.benchmarks_due?.measuring?.run,'controller\'s active benchmark');
  keep(state.benchmarks_due?.measuring?.job?.outcome,'controller\'s benchmark job');
  if(state.bench_publication && !state.bench_publication.settled)keep(state.bench_publication.run,'controller\'s benchmark awaiting publication');
  return references;
}

const absent = (error: unknown) => (error as NodeJS.ErrnoException).code==='ENOENT';

/** The run citations of open issues' texts (open-issues.ts). */
export function openIssueRunCitations(texts: readonly OpenIssueText[]): RunCitations['issues'] {
  return texts.flatMap(issue=>{
    const paths = fullCheckRunCitations(issue.text);
    return paths.length?[{number:issue.number,paths}]:[];
  });
}

/** Refuses a folder a live process holds (its working directory, executable
 * or an open file) or one with a mount inside it. */
export function assertUnusedFolder(path: string): void {
  liveReclaimOwnership(path,path);
  const disk = hostObservations().disk(path);
  if(!disk.mountIdentity || disk.mount===path || disk.mountIdentity.descendants.length)throw Error('unproved mount boundary');
}

export function liveRunRetention(repo: string, layout: Layout): RunRetention {
  return {
    citations: openIssues => {
      const accepted = acceptedRevision(repo);
      const records = 'error' in accepted ? accepted : readFullCheckRunCitations(accepted);
      if('error' in records)throw Error('committed record citations unavailable ('+records.error+')');
      return {records,issues:openIssueRunCitations(openIssues())};
    },
    references: () => {
      try{return controllerRunReferences(readState(layout.state,true),layout.runs);}
      catch(error){throw Error(`controller run references unavailable (${String(error)})`,{cause:error});}
    },
    assertUnused: assertUnusedFolder,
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
