import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdirSync,readdirSync,readFileSync,rmSync,writeFileSync} from 'node:fs';
import {dirname,join,relative} from 'node:path';
import type {TestContext} from 'node:test';
import {observeFilesystem} from './filesystem-observations-fixture.ts';
import {Git,type GitResult} from './git.ts';
import {layout} from './layout.ts';
import type {Repository} from './repository-fixture.ts';

type Tree=ReadonlyMap<string,string>;
type Commit={tree:Tree;parent:string|null;message:string;timestamp:string};
type Worktree={head:string|null;branch:string|null;staged:Map<string,string|undefined>};

const ok=(stdout=''):GitResult=>({status:0,stdout,stderr:''});
const refused=(stderr:string):GitResult=>({status:1,stdout:'',stderr});
const matches=(path:string,spec:string)=>path===spec||path.startsWith(spec.endsWith('/')?spec:spec+'/');
const changed=(base:Tree,next:Tree)=>[...new Set([...base.keys(),...next.keys()])].filter(path=>base.get(path)!==next.get(path)).sort();
const key=(value:unknown)=>createHash('sha1').update(JSON.stringify(value)).digest('hex');

/** The history fixtures move complete files. Supply exact-match rename observations. */
function toolingChanges(before:Tree,after:Tree,spec:string):string[]{
  const paths=changed(before,after).filter(path=>matches(path,spec));
  const added=new Set(paths.filter(path=>!before.has(path)));
  const removed=paths.filter(path=>!after.has(path));
  const rows:string[]=[];
  for(const from of removed){
    const to=[...added].find(path=>after.get(path)===before.get(from));
    if(to===undefined)rows.push('D',from);
    else{
      added.delete(to);
      rows.push('R100',from,to);
    }
  }
  for(const path of added)rows.push('A',path);
  return rows;
}

function patch(base:Tree,ours:Tree,theirs:Tree):Tree|null{
  const next=new Map(ours);
  for(const path of changed(base,theirs)){
    const before=base.get(path),left=ours.get(path),right=theirs.get(path);
    if(left!==before&&left!==right)return null;
    if(right===undefined)next.delete(path);
    else next.set(path,right);
  }
  return next;
}

class History {
  readonly refs=new Map<string,string>();
  readonly remote=new Map<string,string>();
  readonly commits=new Map<string,Commit>();
  readonly trees=new Map<string,Tree>();
  readonly worktrees=new Map<string,Worktree>();
  readonly empty:Tree=new Map();

  constructor(root:string){
    this.worktrees.set(root,{head:null,branch:'refs/heads/main',staged:new Map()});
  }

  head(w:Worktree):string|null{
    return w.branch===null?w.head:this.refs.get(w.branch)??null;
  }
  commit(w:Worktree,rev:string):string|null{
    const name=rev.replace(/\^\{commit\}$/,'');
    if(name.endsWith('^')||name.endsWith('^1')){
      const base=this.commit(w,name.replace(/\^1?$/,''));
      return base?this.commits.get(base)!.parent:null;
    }
    if(name==='HEAD')return this.head(w);
    if(this.commits.has(name))return name;
    return this.refs.get(name)??this.refs.get('refs/heads/'+name)??null;
  }

  tree(sha:string|null):Tree {return sha===null?this.empty:this.commits.get(sha)!.tree;}
  treeId(tree:Tree):string{
    const sha=key([...tree].sort(([a],[b])=>a.localeCompare(b,'en')));
    this.trees.set(sha,tree);
    return sha;
  }
  object(tree:Tree,parent:string|null,message:string,env:NodeJS.ProcessEnv):string{
    const timestamp=env.GIT_COMMITTER_DATE??'2026-11-06T12:00:00Z';
    const sha=key([this.treeId(tree),parent,message,timestamp]);
    this.commits.set(sha,{tree,parent,message,timestamp});
    return sha;
  }
  installHead(w:Worktree,sha:string):void{
    if(w.branch)this.refs.set(w.branch,sha);
    else w.head=sha;
  }
  ancestry(head:string|null):string[]{
    const history:string[]=[];
    for(let at=head;at;at=this.commits.get(at)!.parent)history.push(at);
    return history;
  }
  range(w:Worktree,range:string):string[]{
    const [base,tip]=range.split('..');
    const exclude=new Set(this.ancestry(this.commit(w,base!)));
    return this.ancestry(this.commit(w,tip!)).filter(sha=>!exclude.has(sha));
  }

  working(root:string):Tree{
    const found=new Map<string,string>();
    for(const row of readdirSync(root,{recursive:true,withFileTypes:true})){
      if(!row.isFile())continue;
      const path=join(row.parentPath,row.name),name=relative(root,path);
      if(name!=='.git')found.set(name,readFileSync(path,'utf8'));
    }
    return found;
  }

  write(root:string,path:string,text:string|undefined):void{
    const full=join(root,path);
    if(text===undefined){rmSync(full,{force:true});return;}
    mkdirSync(dirname(full),{recursive:true});
    writeFileSync(full,text);
  }

  checkout(root:string,w:Worktree,sha:string):void{
    const next=this.tree(sha);
    for(const path of this.tree(this.head(w)).keys())if(!next.has(path))this.write(root,path,undefined);
    for(const [path,text] of next)this.write(root,path,text);
    w.branch=null;
    w.head=sha;
    w.staged.clear();
  }

  command(root:string,args:string[],env:NodeJS.ProcessEnv,input?:string):GitResult{
    const [command,...argv]=args;
    if(command==='-C')return this.command(argv[0]!,argv.slice(1),env,input);
    const w=this.worktrees.get(root);
    if(command==='rev-parse'&&argv.includes('--git-dir'))return w?ok('.git'):refused('not a worktree');
    assert.ok(w,'git observation outside a supplied worktree: '+root+' '+args.join(' '));
    const value=(index:number)=>argv[index]!;
    const commit=(name:string)=>this.commit(w,name);
    const requireCommit=(name:string)=>{const sha=commit(name);assert.ok(sha,'unknown fixture revision: '+name);return sha;};
    const head=this.head(w);
    const files=this.tree(head);
    switch(command){
      case 'rev-parse':{
        const rev=argv.at(-1)!;
        if(rev.endsWith('^{tree}'))return ok(this.treeId(this.tree(requireCommit(rev.slice(0,-7)))));
        const sha=commit(rev);
        return sha?ok(argv.includes('--short=12')?sha.slice(0,12):sha):refused(argv.includes('--quiet')?'':'unknown revision: '+rev);
      }
      case 'rev-list':return ok(this.range(w,argv.at(-1)!).reverse().join('\n'));
      case 'log':{
        if(argv.includes('--format=%x01%H')){
          const separator=argv.indexOf('--');
          assert.deepEqual(argv.slice(0,separator-1),['--first-parent','-M','--diff-filter=ADR','--name-status','-z','--format=%x01%H']);
          const spec=value(separator+1);
          const records=this.range(w,value(separator-1)).flatMap(sha=>{
            const row=this.commits.get(sha)!;
            const difference=toolingChanges(this.tree(row.parent),row.tree,spec);
            return difference.length?['\x01'+sha+'\0\n'+difference.join('\0')+'\0']:[];
          });
          return ok(records.join(''));
        }
        const revisions=argv.at(-1)!.includes('..')?this.range(w,argv.at(-1)!):[requireCommit(argv.at(-1)!)];
        return ok(revisions.map(sha=>{
          const row=this.commits.get(sha)!;
          if(argv.includes('--format=%cI'))return row.timestamp;
          if(argv.includes('--format=%P'))return row.parent??'';
          return argv.includes('--format=%s')?row.message.split('\n')[0]:row.message;
        }).join('\n'));
      }
      case 'merge-base':
        assert.equal(value(0),'--is-ancestor');
        return this.ancestry(commit(value(2))).includes(requireCommit(value(1)))?ok():refused('not an ancestor');
      case 'update-ref':{
        if(value(0)==='-d'){this.refs.delete(value(1));return ok();}
        const offset=value(0)==='-m'?2:0,ref=value(offset),sha=requireCommit(value(offset+1));
        const expected=argv[offset+2];
        if(expected!==undefined&&expected!==(this.refs.get(ref)??'0'.repeat(40)))return refused('ref changed');
        this.refs.set(ref,sha);
        return ok();
      }
      case 'branch':this.refs.set('refs/heads/'+value(0),requireCommit(value(1)));return ok();
      case 'for-each-ref':
        return ok([...this.refs].filter(([name])=>name.startsWith(argv.at(-1)!)).map(([name,sha])=>
          `${name} ${sha} ${Date.parse(this.commits.get(sha)!.timestamp)/1000}`).join('\n'));
      case 'ls-remote':{
        const sha=this.remote.get(argv.at(-1)!);
        return ok(sha?`${sha}\t${argv.at(-1)}`:'');
      }
      case 'push':{
        const [rev,ref]=argv.at(-1)!.split(':');
        this.remote.set(ref!,requireCommit(rev!));return ok();
      }
      case 'show':{
        const spec=argv.at(-1)!,colon=spec.indexOf(':');
        const text=this.tree(requireCommit(spec.slice(0,colon))).get(spec.slice(colon+1));
        return text===undefined?refused('unknown path: '+spec):ok(text);
      }
      case 'ls-tree':{
        const sep=argv.indexOf('--'),tree=this.tree(requireCommit(argv[sep-1]!));
        const paths=[...tree.keys()].filter(path=>argv.slice(sep+1).some(spec=>matches(path,spec))).sort();
        if(argv.includes('--format=%(objectname)'))return ok(paths.map(path=>this.treeId(new Map([[path,tree.get(path)!]]))).join('\n'));
        return ok(argv.includes('-z')?paths.map(path=>path+'\0').join(''):paths.join('\n'));
      }
      case 'diff':{
        if(argv.includes('--cached'))return ok([...w.staged.keys()].sort().join('\n'));
        assert.equal(value(0),'--name-only');
        const names=changed(this.tree(requireCommit(value(1))),this.tree(requireCommit(value(2))));
        const separator=argv.indexOf('--');
        return ok(names.filter(path=>separator<0||argv.slice(separator+1).some(spec=>matches(path,spec))).join('\n'));
      }
      case 'status':{
        const working=this.working(root);
        const rows=changed(files,working).flatMap(path=>{
          if(!files.has(path)&&argv.includes('--untracked-files=no')&&!w.staged.has(path))return [];
          return [(w.staged.has(path)?'M ':files.has(path)?' M':'??')+' '+path];
        });
        return ok(argv.includes('-z')?rows.map(line=>line+'\0').join(''):rows.join('\n'));
      }
      case 'worktree':{
        assert.equal(value(0),'add');
        const dir=argv.at(-2)!,sha=requireCommit(argv.at(-1)!);
        const newTree:Worktree={head:null,branch:null,staged:new Map()};
        this.worktrees.set(dir,newTree);
        mkdirSync(dir,{recursive:true});
        writeFileSync(join(dir,'.git'),'observed worktree\n');
        this.checkout(dir,newTree,sha);
        return ok();
      }
      case 'checkout':this.checkout(root,w,requireCommit(argv.at(-1)!));return ok();
      case 'clean':
        for(const path of this.working(root).keys())if(!files.has(path))this.write(root,path,undefined);
        return ok();
      case 'add':{
        const working=this.working(root),specs=argv.filter(path=>!path.startsWith('-'));
        for(const path of new Set([...files.keys(),...working.keys()]))if(specs.some(spec=>matches(path,spec)))w.staged.set(path,working.get(path));
        return ok();
      }
      case 'rm':
        for(const path of argv.slice(argv.indexOf('--')+1)){this.write(root,path,undefined);w.staged.set(path,undefined);}
        return ok();
      case 'commit':{
        const next=new Map(files);
        for(const [path,text] of w.staged){if(text===undefined)next.delete(path);else next.set(path,text);}
        this.installHead(w,this.object(next,head,input??value(argv.indexOf('-m')+1),env));
        w.staged.clear();
        return ok();
      }
      case 'mktree':
        assert.equal(input,'','the fixture only supplies an empty tree');
        return ok(this.treeId(this.empty));
      case 'commit-tree':{
        const id=value(0).startsWith('-')?argv.at(-1)!:value(0);
        const tree=id.endsWith('^{tree}')?this.tree(requireCommit(id.slice(0,-7))):this.trees.get(id);
        assert.ok(tree,'unknown fixture tree: '+id);
        const parent=argv.includes('-p')?requireCommit(value(argv.indexOf('-p')+1)):null;
        return ok(this.object(tree,parent,input??value(argv.indexOf('-m')+1),env));
      }
      case 'merge-tree':{
        const base=argv.find(arg=>arg.startsWith('--merge-base='))!.slice('--merge-base='.length);
        const current=this.tree(requireCommit(argv.at(-2)!));
        const next=patch(this.tree(requireCommit(base)),current,this.tree(requireCommit(argv.at(-1)!)));
        return next?ok(this.treeId(next)):{status:1,stdout:this.treeId(current),stderr:''};
      }
      case 'cherry-pick':{
        const picked=this.commits.get(requireCommit(value(0)))!;
        const next=patch(this.tree(picked.parent),files,picked.tree);
        if(!next)return refused('fixture cherry-pick conflict');
        for(const path of changed(files,next))this.write(root,path,next.get(path));
        this.installHead(w,this.object(next,head,picked.message,env));
        return ok();
      }
      default:throw Error('missing Git observation: '+args.join(' '));
    }
  }
}

const fixtures=new WeakMap<TestContext,{disk:ReturnType<typeof observeFilesystem>;histories:History[];count:number}>();

/** Git command answers backed by a private commit graph, shared only by this test's worktrees. */
export function repository(t:TestContext):Repository&Pick<ReturnType<typeof observeFilesystem>,'commands'|'absent'|'holdShared'>{
  let fixture=fixtures.get(t);
  if(!fixture){
    fixture={disk:observeFilesystem(t),histories:[],count:0};
    fixtures.set(t,fixture);
    const histories=fixture.histories;
    t.mock.method(Git.prototype,'try',function(this:Git,args:string[],input?:string){
      const owner=histories.find(history=>history.worktrees.has(this.cwd));
      assert.ok(owner,'no Git adapter owns '+this.cwd);
      return owner.command(this.cwd,args,this.env,input);
    });
  }
  const root=join(fixture.disk.root,String(++fixture.count)),dir=join(root,'repo'),origin=join(root,'origin.git');
  mkdirSync(dir,{recursive:true});
  writeFileSync(join(dir,'.git'),'observed repository\n');
  const history=new History(dir);
  fixture.histories.push(history);
  const git=new Git(dir,{});
  return {root,dir,origin,git,commands:fixture.disk.commands,absent:fixture.disk.absent,holdShared:fixture.disk.holdShared,layout:layout(join(root,'cache')),commit(files,subject){
    for(const [path,text] of Object.entries(files)){
      history.write(dir,path,text??undefined);
      git.run(['add','--',path]);
    }
    git.run(['commit','-m',subject]);
    return git.run(['rev-parse','HEAD']);
  }};
}
