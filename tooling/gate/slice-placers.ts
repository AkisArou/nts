// Where tooling places work in a named slice. systemd creates a missing
// slice and each missing ancestor implicitly, bound to nothing and never
// stopped: thousands of such empty memory cgroups starved the kernel's
// reclaim into global OOM kills (#1369). Each placer below either places in
// a rank slice, joins a slice it started bound to its owner, or checks the
// placement through bound-slice.ts's requirePlacement. Review each new
// caller for the cwd, environment and descriptors carried by the launch:
// a run's private scratch stays in its hierarchy or in a unit bound to it.

import {posix} from 'node:path';
import type {Node} from 'typescript/ast';
import type {SourceFacts} from './source-facts.ts';

const PLACERS: Record<string, string> = {
  "tooling/gate/scopes/bound-slice.ts": "requirePlacement before each start; rankedScopeArgs places through toolingSliceArgs",
  "tooling/gate/tooling-slice.ts": "toolingSliceArgs: the enclosing run's bound slice or a rank slice",
  "tooling/gate/test-unit.ts": "requirePlacement('join') for a test unit's --slice",
  "tooling/census/worker-memory.ts": "requirePlacement for its aggregate; workers' scopes in their own bound worker slices",
  "tooling/gate/admit.ts": "a job's scope in the slice it started with startBoundSlice",
  "tooling/gate/affinity.ts": "a cpuset scope bound and ordered to its launcher",
  "tooling/gate/affinity/main.ts": "launches the bound cpuset scope from affinity.ts, carrying the gate lock descriptor",
  "tooling/gate/tooling-load.ts": "a scope in the slice it started with startBoundSlice",
  "tooling/gate/tooling-runner.ts": "a scope in the slice it started with startBoundSlice",
  "tooling/gate/scopes/step-scope.ts": "the supervisor's scope in the slice it started with startBoundSlice",
  "tooling/gate/rust-test-measurement.ts": "a scope in the slice it started with startBoundSlice, bound to its launcher",
  "tooling/full-check/measure-command.ts": "a run's unit in the slice it started with startBoundSlice",
  "tooling/full-check/unit.ts": "the full check's rank slice",
  "tooling/full-check/background.ts": "a controller-owned background unit, in the enclosing tooling slice when supplied or the full-check rank hierarchy",
  "tooling/full-check/bench-session.ts": "a session bound and ordered to its measurement owner",
  "tooling/landing/check-command.ts": "rerun uses rankedScopeArgs to bind the new scope to the launcher",
  "tooling/landing/worker-proof.ts": "the proof uses rankedScopeArgs to bind the new scope to the launcher",
  "tooling/landing/queue.ts": "the landing's rank slice",
  "tooling/gate/run-temporary-lifetime.ts": "the run temporary backstop joins its owner unit's own slice through requirePlacement('join'), so that slice's stop waits for its ExecStopPost (#1586)",
  "tooling/gate/run-temporary-placement.ts": "reads exact systemd unit placement; places nothing",
  "tooling/gate/shell-commands.ts": "names systemd-run's option; places nothing",
  "tooling/gate/test-timing-reviewed.ts": "quotes reviewed test source; places nothing",
};

const RULE = "tooling/gate/slice-placers.ts";
const test = (file: string) => /\.test\.[cm]?[jt]s$|-fixture\.[cm]?[jt]s$/.test(file);
const placement = /--slice(?:=|\b(?!\d))|\bSlice=|["']Slice["']|\b(?:scopeArgs|rankedScopeArgs|startBoundSlice|toolingSliceArgs)\s*\(/;

// Review each raw start's actual argument vector. Repeating a route here
// allows that many starts. A new start in a reviewed file still needs review.
type Route = 'worker'|'worker-command'|'binding'|'cpuset'|'slice'|'slice-with-owner'
  |'slice-properties'|'backstop'|'fixture'|'accounting'|'forward-args'|'proof';
const RAW_STARTS:Readonly<Record<string,readonly Route[]>>={
  'tooling/census/worker-memory.ts':['slice-properties','worker'],
  'tooling/census/worker-pool.ts':['worker'],
  'tooling/chromium/browser.ts':['binding'],
  'tooling/differential/oracle-batch.ts':['worker'],
  'tooling/differential/oracle-dependencies.ts':['worker'],
  'tooling/differential/oracle-execution.ts':['worker'],
  'tooling/full-check/background.ts':['binding'],
  'tooling/full-check/bench-session.ts':['binding'],
  'tooling/full-check/measure-command.ts':['slice-with-owner'],
  'tooling/gate/active-command.ts':['worker-command'],
  'tooling/gate/affinity/main.ts':['cpuset'],
  'tooling/gate/run-temporary-lifetime.ts':['backstop'],
  'tooling/gate/scopes/bound-slice.ts':['slice-properties'],
  'tooling/gate/test-unit.ts':['accounting','fixture'],
  'tooling/gate/token-command.ts':['worker'],
  'tooling/gate/tooling-load.ts':['slice-with-owner'],
  'tooling/gate/tooling-runner.ts':['slice'],
  'tooling/gate/user-manager.ts':['forward-args','forward-args','forward-args','forward-args'],
  'tooling/landing/dry-run.ts':['proof'],
};
const rawStart=/\b(?:spawn(?:Sync|Child)?|execFile(?:Sync)?|activeCommand|observeCommand)\s*\(\s*['"](?:\/usr\/bin\/)?systemd-run['"]\s*,(?!\s*\[\s*['"]--version['"])|['"]StartTransientUnit['"]\s*,|(?<!function )\bstartTransientUnit\s*\(|(?:^|[\n;&|])\s*(?:exec\s+)?systemd-run\s+--user/g;

type Launch = {argument?:Node|undefined;options:readonly Node[]};

function launchArguments(facts:SourceFacts,start:RegExpMatchArray):Launch|undefined{
  const {ast,source}=facts;
  const at=start.index!+start[0].search(/\S/);
  if(/^['"]StartTransientUnit/.test(start[0])){
    // The D-Bus method can be in a busctl array or passed to manager().
    const method=facts.ofKind(ast.SyntaxKind.StringLiteral).find(node=>node.end>at&&node.pos<=at&&source.slice(at,node.end).slice(1,-1)==='StartTransientUnit');
    const vector=method&&facts.parents.get(method);
    if(vector&&ast.isArrayLiteralExpression(vector))return {options:vector.elements};
    if(vector&&ast.isCallExpression(vector))return {options:vector.arguments};
    return;
  }
  const open=start[0].indexOf('(');
  if(open<0)return; // A raw shell start has no checked argument owner.
  const calleeEnd=at+start[0].slice(0,open).trimEnd().length;
  const call=facts.calls.find(node=>node.expression.pos<=at&&node.expression.end===calleeEnd);
  if(!call)return;
  const argument=call.arguments[start[0].startsWith('startTransientUnit')?0:1];
  const vector=argument&&facts.resolve(argument);
  return {argument,options:vector&&ast.isArrayLiteralExpression(vector)?vector.elements:[]};
}

function consumes(facts:SourceFacts,launch:Launch,route:Route):boolean{
  const {ast}=facts;
  const {argument,options}=launch;
  const argumentText=argument&&facts.code(argument);
  const optionNames=options.map(option=>ast.isStringLiteralLikeNode(option)?option.text:undefined);
  const spread=options.flatMap(option=>ast.isSpreadElement(option)?[option.expression]:[]);
  const callFrom=(name:string,owner:string)=>spread.some(expression=>{
    const value=facts.resolve(expression);
    if(!ast.isCallExpression(value))return false;
    const target=facts.name(value.expression,false),suffix='.'+name;
    return target.endsWith(suffix)&&posix.join(posix.dirname(facts.file),target.slice(0,-suffix.length))===owner;
  });
  const optionValue=(prefix:string)=>{
    for(const node of options){
      if(ast.isTemplateExpression(node)&&node.head.text===prefix&&node.templateSpans.length===1&&node.templateSpans[0]!.literal.text==='')return node.templateSpans[0]!.expression;
      if(ast.isBinaryExpression(node)&&node.operatorToken.kind===ast.SyntaxKind.PlusToken&&ast.isStringLiteralLikeNode(node.left)&&node.left.text===prefix)return node.right;
    }
    return undefined;
  };
  const joinedSlice=()=>{
    const slice=optionValue('--slice='),binding=slice&&facts.binding(slice);
    return slice&&binding&&facts.calls.some(call=>call.end<slice.pos&&call.arguments[0]&&facts.binding(call.arguments[0])===binding&&
      facts.name(call.expression,false).endsWith('/bound-slice.ts.startBoundSlice'));
  };
  const ownerOption=(property:string)=>{
    const value=optionValue('--property='+property+'=');
    return value&&facts.code(value)==='owner';
  };
  switch(route){
    case 'worker':return argumentText==='scope.argv';
    case 'worker-command':return argumentText==='worker.scope.argv';
    case 'binding':return callFrom('temporaryScopeBinding','tooling/gate/run-temporary-lifetime.ts');
    case 'cpuset':return callFrom('scopeArgs','tooling/gate/affinity.ts');
    case 'slice':return Boolean(joinedSlice());
    case 'slice-with-owner':return Boolean(joinedSlice()&&ownerOption('BindsTo')&&ownerOption('After'));
    case 'slice-properties':return spread.some(expression=>{
      const value=facts.resolve(expression);
      return ast.isCallExpression(value)&&facts.name(value.expression,false).split('.').at(-1)==='bindsToProperties';
    });
    case 'backstop':return spread.some(expression=>{
      const value=facts.resolve(expression);
      if(!ast.isCallExpression(value)||!ast.isPropertyAccessExpression(value.expression)||value.expression.name.text!=='flat')return false;
      const properties=facts.resolve(value.expression.expression);
      return ast.isArrayLiteralExpression(properties)&&['BindsTo','Before'].every(key=>properties.elements.some(property=>
        ast.isArrayLiteralExpression(property)&&property.elements[0]&&ast.isStringLiteralLikeNode(property.elements[0])&&property.elements[0].text===key));
    });
    case 'fixture':return argumentText==='launch.args';
    case 'accounting':return optionNames.includes('BindsTo')&&optionNames.includes('After');
    case 'forward-args':return optionNames[0]==='--user'&&spread.some(expression=>facts.code(expression)==='args');
    case 'proof':return argumentText==='args'&&facts.binding(argument!)?.kind==='parameter';
  }
}

export function temporaryLaunchProblems(facts:SourceFacts):string[]{
  const {file,source}=facts;
  if(test(file)||file===RULE||file==='tooling/gate/test-timing-reviewed.ts')return [];
  const reviewed=[...(RAW_STARTS[file]??[])];
  return [...source.matchAll(rawStart)].flatMap(start=>{
    const launch=launchArguments(facts,start);
    const route=launch?reviewed.findIndex(candidate=>consumes(facts,launch,candidate)):-1;
    if(route>=0){reviewed.splice(route,1);return [];}
    return [`${file}:${facts.line(start.index!)}: systemd launch can carry run scratch without a checked binding; use a bound slice or temporaryScopeBinding and review the launch in ${RULE} (#1587)`];
  });
}

/** A slice placement in `source` (at `file`, relative to the root) outside the reviewed placers. */
export function slicePlacementProblems(file: string, source: string): string[] {
  if (test(file) || file === RULE || file in PLACERS || !placement.test(source)) return [];
  return [`${file}: places work in a named slice; place it through bound-slice.ts's requirePlacement or startBoundSlice, account for the run temporary handoff, and list the file in ${RULE} (#1369, #1587)`];
}
