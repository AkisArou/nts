// Which Cargo test targets a Rust source path can change. Pure: the caller
// supplies the crate graph, the harness layout and the two source scans, all
// computed fresh from the tree being selected; nothing here is stored.
//
// A target is named by its root source, which Cargo gives each target alone:
// `compiler/core/src/lib.rs`, `tooling/cli/src/main.rs`,
// `compiler/core/tests/integration_scalars.rs`. tests.mjs runs the recorded
// test binaries whose Cargo target has one of these sources.

export type RustTestTarget={package:string;kind:string;name:string;source:string};
export type RustTargetPackage={name:string;directory:string;targets:readonly RustTestTarget[];
  /** Every local dependency, by directory and Cargo kind (normal, dev, build). */
  dependencies:readonly {directory:string;kind:string}[]};
export type RustTargetGraph={
  packages:readonly RustTargetPackage[];
  /** Harness roots, their `#[path]` case modules and shared helpers, to the harness targets that compile them. */
  harnessFiles:ReadonlyMap<string,readonly string[]>;
  /** A `.rs` file to the `.rs` files whose `#[path]` attribute names it. */
  includers:ReadonlyMap<string,readonly string[]>;
  /** A `.rs` file to the binary target names it runs (`CARGO_BIN_EXE_<bin>`, `NTS_BIN`, `target/<profile>/<bin>`). */
  binaryRuns:ReadonlyMap<string,readonly string[]>;
  /** Why the harness layout cannot attribute a test file: every source then owes every target. */
  problem?:string;
};
export const rustTargetId=(target:Pick<RustTestTarget,'source'>)=>target.source;
/** The binaries a test names without a Cargo edge to their package. */
export const BINARY_VARIABLES:Readonly<Record<string,string>>={NTS_BIN:'nts',NTS_SUITE_BIN:'nts-suite'};

/** The binaries `source` runs: Cargo's CARGO_BIN_EXE_ names, the gate's
 * compiler variables, and a literal `target/<profile>/<bin>` path. Comments
 * count too: a binary named only in prose costs a target, never a miss. */
export function binariesRun(source:string):string[]{
  const names=new Set<string>();
  for(const match of source.matchAll(/CARGO_BIN_EXE_([A-Za-z0-9_-]+)/g))names.add(match[1]!);
  for(const [variable,binary]of Object.entries(BINARY_VARIABLES))if(new RegExp('\\b'+variable+'\\b').test(source))names.add(binary);
  for(const match of source.matchAll(/target\/(?:release|debug|nts-dev)\/([A-Za-z0-9_-]+)/g))names.add(match[1]!);
  return [...names].sort();
}

/** The files a `#[path = "..."]` attribute in `file` names, resolved against
 * the file's own directory (Rust's rule outside inline module blocks). */
export function pathAttributes(file:string,source:string):string[]{
  const directory=file.includes('/')?file.slice(0,file.lastIndexOf('/')):'';
  const out=new Set<string>();
  for(const match of source.matchAll(/#\[path\s*=\s*"([^"\n]+)"\]/g)){
    const parts=(directory?directory.split('/'):[]);
    for(const part of match[1]!.split('/')){
      if(part==='..')parts.pop();else if(part!=='.'&&part!=='')parts.push(part);
    }
    out.add(parts.join('/'));
  }
  return [...out].sort();
}

export type RustTargetReach={
  /** Every test target the tests step runs. */
  all:string[];
  /** Why no source can be attributed (the harness layout's problems), when that is so. */
  problem?:string;
  /** The targets a change to `path` owes, or `null` when no owner is known. */
  ofSource(path:string):Set<string>|null;
  /** A package's own targets and those of every package that links it, by any kind, or runs its binary. */
  ofPackage(directory:string):Set<string>;
};

export function rustTargetReach(graph:RustTargetGraph):RustTargetReach{
  const byDirectory=new Map(graph.packages.map(row=>[row.directory,row]));
  const users=new Map<string,Set<string>>();
  for(const row of graph.packages)for(const dependency of row.dependencies){
    if(!byDirectory.has(dependency.directory)||dependency.directory===row.directory)continue;
    let set=users.get(dependency.directory);if(!set){set=new Set();users.set(dependency.directory,set);}
    set.add(row.directory);
  }
  const binaryPackage=new Map<string,string>();
  for(const row of graph.packages)for(const target of row.targets)if(target.kind==='bin')binaryPackage.set(target.name,row.directory);
  // The files that run a binary, by the package that builds it.
  const runners=new Map<string,string[]>();
  for(const [file,binaries]of graph.binaryRuns)for(const binary of binaries){
    const owner=binaryPackage.get(binary);if(owner===undefined)continue;
    const list=runners.get(owner)??[];list.push(file);runners.set(owner,list);
  }
  const crateOf=(path:string)=>{
    let best:RustTargetPackage|undefined;
    for(const row of graph.packages)if((row.directory===''||path.startsWith(row.directory+'/'))&&(!best||row.directory.length>best.directory.length))best=row;
    return best;
  };
  // A change moves along "is compiled into", "links" and "runs": from a
  // source to its harness, package or includers, from a package to the
  // packages that depend on it by any Cargo kind and to the files that run
  // its binary. Each node reached contributes its own targets.
  type Node=`package:${string}`|`source:${string}`;
  function walk(start:Node):Set<string>{
    const out=new Set<string>(),seen=new Set<Node>([start]),queue:Node[]=[start];
    const visit=(node:Node)=>{if(!seen.has(node)){seen.add(node);queue.push(node);}};
    while(queue.length){
      const node=queue.shift()!;
      if(node.startsWith('package:')){
        const directory=node.slice('package:'.length);
        for(const target of byDirectory.get(directory)?.targets??[])out.add(rustTargetId(target));
        for(const user of users.get(directory)??[])visit(`package:${user}`);
        for(const file of runners.get(directory)??[])visit(`source:${file}`);
        continue;
      }
      const path=node.slice('source:'.length);
      const harnesses=graph.harnessFiles.get(path)??[];
      for(const target of harnesses)out.add(target);
      const crate=crateOf(path);
      if(!harnesses.length&&crate){
        const local=crate.directory?path.slice(crate.directory.length+1):path;
        // A test module no harness declares is one of its package's harnesses'.
        if(local.startsWith('tests/')){
          for(const target of crate.targets)if(target.kind==='test')out.add(rustTargetId(target));
        }else visit(`package:${crate.directory}`);
      }
      for(const includer of graph.includers.get(path)??[])visit(`source:${includer}`);
    }
    return out;
  }
  const owned=(path:string)=>graph.harnessFiles.has(path)||crateOf(path)!==undefined||(graph.includers.get(path)?.length??0)>0;
  return {all:[...new Set(graph.packages.flatMap(row=>row.targets.map(rustTargetId)))].sort(),...(graph.problem?{problem:graph.problem}:{}),
    ofSource:path=>!graph.problem&&owned(path)?walk(`source:${path}`):null,
    ofPackage:directory=>walk(`package:${directory}`)};
}

/** The Rust test targets a range selection's checks owe, by root source:
 * null when they owe no `tests` step, "all" when they owe it whole (a rule
 * that could not attribute a path, or the full gate), else the targets. The
 * one derivation for every caller: the landing's selection (ruleSelect) and
 * the inner loop's both read it, so neither can run fewer tests than the
 * other. */
export function owedRustTestTargets(checks:{steps:'all'|readonly string[];rust?:string|null}):string[]|'all'|null{
  if(checks.steps!=='all'&&!checks.steps.includes('tests'))return null;
  return checks.rust?checks.rust.split('\n'):'all';
}

/** NTS_RUST_TARGETS for owed targets: tests.mjs runs every target when it is unset. */
export function rustTargetsValue(owed:readonly string[]|'all'):string|undefined{
  return owed==='all'?undefined:[...owed].join('\n');
}

/** The landing's narrowing, read from NTS_RUST_TARGETS: one target root
 * source per line, or undefined for every target. A line that is not a
 * repository-relative `.rs` path is refused by name. */
export function owedRustTargets(value:string|undefined):Set<string>|undefined{
  if(!value)return undefined;
  const lines=value.split('\n').filter(Boolean);
  for(const line of lines)if(!/^[^\s/][^\s]*\.rs$/.test(line)||line.split('/').some(part=>part==='..'||part==='.'))
    throw Error('NTS_RUST_TARGETS names '+JSON.stringify(line)+', not a target\'s root source');
  return new Set(lines);
}

/** The recorded test binaries a narrowed run replays, by their Cargo target's
 * root source, and the owed targets no binary was recorded for: a stale list. */
export function narrowReplay<T>(recorded:readonly T[],source:(binary:T)=>string|undefined,owed:ReadonlySet<string>|undefined):{replayed:T[];missing:string[]}{
  if(!owed)return {replayed:[...recorded],missing:[]};
  const replayed=recorded.filter(binary=>owed.has(source(binary)??''));
  const ran=new Set(replayed.map(source));
  return {replayed,missing:[...owed].filter(target=>!ran.has(target)).sort()};
}
