// The Rust test targets the inner loop runs: the landing's own reach
// selection (owed-range.ts's selectRange, read through rust-target-reach.ts's
// owedRustTestTargets, as tooling/landing/rules.ts reads it), over the range
// the landing would check for this tree's work.
//
//   node tooling/gate/inner-selection.ts <base> <answer.json>
//
// The range runs from the merge base of <base> and HEAD, as the landing's
// does from main's, to the work as it stands: HEAD when the tree is clean,
// else a commit object of the working tree (snapshotWork). Uncommitted work is
// then selected exactly as the landing selects it once committed. The answer
// is `{base, tip, targets}`, where targets is null (no `tests` step owed),
// "all", or the targets' root sources. A failure writes no answer and exits
// non-zero; inner.ts then runs every target, never fewer.
import {spawnSync} from 'node:child_process';
import {mkdtempSync,rmSync} from 'node:fs';
import {homedir} from 'node:os';
import {dirname,join,resolve} from 'node:path';
import {fileURLToPath} from 'node:url';
import {gitArguments} from './git-arguments/main.ts';
import {durableRecord} from './durable-record.ts';
import {runAsCommand} from '../differential/command-entry/main.ts';
import {selectRange,type RangeSelection} from './owed-range.ts';
import {owedRustTestTargets} from './rust-target-reach.ts';
import {reportAbsent,type AbsentFromCandidate} from './candidate-workspace.ts';

const ROOT=resolve(dirname(fileURLToPath(import.meta.url)),'../..');

/** What the selection answers: the range it read and the targets it owes. */
/** `absent`: what the base's rules owe that the candidate's Cargo workspace no longer has. */
export type InnerSelection={base:string;tip:string;targets:string[]|'all'|null;absent?:AbsentFromCandidate};

function git(root:string,args:readonly string[],env:NodeJS.ProcessEnv=process.env,input?:string):string{
  const result=spawnSync('git',gitArguments(args),{cwd:root,env,encoding:'utf8',maxBuffer:1<<26,...(input===undefined?{}:{input})});
  if(result.error)throw result.error;
  if(result.status!==0)throw Error('git '+args.join(' ')+' exited '+String(result.status)+': '+result.stderr.trim());
  return result.stdout.trim();
}

/**
 * The tree's work as one commit: HEAD when nothing differs from it, else a
 * commit object whose parent is HEAD and whose tree is the working tree's --
 * modified, deleted and untracked files alike, as `git add -A` sees them, so
 * ignored files stay out. It is built in a private index seeded from HEAD,
 * so neither the tree's index nor any ref changes; the selection pins the
 * commit for as long as it reads it.
 */
export function snapshotWork(root:string,env:NodeJS.ProcessEnv=process.env):string{
  const head=git(root,['rev-parse','--verify','HEAD^{commit}'],env);
  const scratch=mkdtempSync(join(env.TMPDIR??join(homedir(),'.cache/nts-tmp'),'inner-snapshot-'));
  try{
    const indexed={...env,GIT_INDEX_FILE:join(scratch,'index')};
    git(root,['read-tree',head],indexed);
    git(root,['add','-A','--','.'],indexed);
    const tree=git(root,['write-tree'],indexed);
    if(tree===git(root,['rev-parse','--verify','HEAD^{tree}'],env))return head;
    const identity={...env,GIT_AUTHOR_NAME:'nts inner loop',GIT_AUTHOR_EMAIL:'inner@nts',GIT_COMMITTER_NAME:'nts inner loop',GIT_COMMITTER_EMAIL:'inner@nts'};
    return git(root,['commit-tree',tree,'-p',head,'-F','-'],identity,'inner loop: the uncommitted work\n');
  }finally{rmSync(scratch,{recursive:true,force:true});}
}

/** The landing's Rust test selection for this tree's work against `base`.
 * `select` is the range's rule evaluation; a test supplies its answer. */
export function innerSelection(root:string,base:string,env:NodeJS.ProcessEnv=process.env,
  select:(root:string,range:string,env:NodeJS.ProcessEnv)=>RangeSelection=selectRange):InnerSelection{
  const tip=snapshotWork(root,env);
  const from=git(root,['merge-base',base,tip],env);
  const range=select(root,from+'..'+tip,env);
  return {base:from,tip,targets:owedRustTestTargets(range.checks),...(range.absent?{absent:range.absent}:{})};
}

runAsCommand(import.meta.url,async()=>{
  const [base,answer]=process.argv.slice(2);
  if(!base||!answer){console.error('usage: node tooling/gate/inner-selection.ts <base> <answer.json>');return 2;}
  const selection=innerSelection(ROOT,base);
  reportAbsent(selection.absent,line=>console.log('inner loop: '+line));
  durableRecord(answer,selection);
  return 0;
},{realpath:true});
