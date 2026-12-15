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
  |'slice-properties'|'backstop'|'fixture'|'accounting'|'forward-args'|'proof'
  |'ranked'|'step-supervisor'|'step-command'|'admit-job'|'optional-worker';
const RAW_STARTS:Readonly<Record<string,readonly Route[]>>={
  'tooling/census/worker-memory.ts':['slice-properties','worker','worker'],
  'tooling/census/worker-pool.ts':['worker'],
  'tooling/chromium/browser.ts':['binding'],
  'tooling/differential/oracle-batch.ts':['worker'],
  'tooling/differential/oracle-dependencies.ts':['worker'],
  'tooling/differential/oracle-execution.ts':['worker'],
  'tooling/full-check/background.ts':['binding'],
  'tooling/full-check/bench-session.ts':['binding'],
  'tooling/full-check/measure-command.ts':['slice-with-owner'],
  'tooling/gate/active-command.ts':['worker-command'],
  'tooling/gate/admit.ts':['ranked','admit-job'],
  'tooling/gate/affinity.ts':['cpuset','cpuset'],
  'tooling/gate/affinity/main.ts':['cpuset'],
  'tooling/gate/case-spawn.ts':['optional-worker'],
  'tooling/gate/cputime.mjs':['optional-worker'],
  'tooling/gate/run-temporary-lifetime.ts':['backstop'],
  'tooling/gate/run.mjs':['step-command'],
  'tooling/gate/rust-test-measurement.ts':['cpuset'],
  'tooling/gate/scopes/bound-slice.ts':['slice-properties'],
  'tooling/gate/scopes/step-scope.ts':['step-supervisor'],
  'tooling/gate/test-unit.ts':['accounting','fixture'],
  'tooling/gate/token-command.ts':['worker'],
  'tooling/gate/tooling-load.ts':['slice-with-owner'],
  'tooling/gate/tooling-runner.ts':['slice'],
  'tooling/gate/user-manager.ts':['forward-args','forward-args','forward-args','forward-args'],
  'tooling/landing/check-command.ts':['ranked'],
  'tooling/landing/dry-run.ts':['proof'],
};
const shellStart=/(?:^|[\n;&|])\s*(?:exec\s+)?systemd-run\s+--user/g;
const systemdRun=/(?:^|\/)systemd-run$/;
const placementOwner='tooling/gate/scopes/bound-slice.ts';
const temporaryOwner='tooling/gate/run-temporary-lifetime.ts';

type Launch = {at:number;argument?:Node|undefined;options:readonly Node[];method?:Node};

function launchVector(facts:SourceFacts,at:number,argument:Node|undefined):Launch{
  const vector=argument&&facts.resolve(argument);
  return {at,argument,options:vector&&facts.ast.isArrayLiteralExpression(vector)?vector.elements:[]};
}

function fromOwner(facts:SourceFacts,value:Node,name:string,owner:string):boolean{
  if(!facts.ast.isCallExpression(value))return false;
  const target=facts.name(value.expression,false),suffix='.'+name;
  return target.endsWith(suffix)&&posix.join(posix.dirname(facts.file),target.slice(0,-suffix.length))===owner;
}

function objectField(facts:SourceFacts,input:Node|undefined,key:string):Node|undefined{
  const {ast}=facts,object=input&&facts.resolve(input);
  if(!object||!ast.isObjectLiteralExpression(object))return;
  for(const field of object.properties){
    if(ast.isPropertyAssignment(field)&&facts.code(field.name)===key)return field.initializer;
    if(ast.isShorthandPropertyAssignment(field)&&facts.code(field.name)===key)return field.name;
  }
  return undefined;
}

/** Raw launches can pass an executable path and argv separately, or package
 * them in a command descriptor for a spawn owner. Check the same vector in
 * either form. JSON diagnostics describe a launch without starting one. */
function launches(facts:SourceFacts):Launch[]{
  const {ast}=facts,rows:Launch[]=[];
  const literal=(node:Node|undefined,match:RegExp)=>node&&ast.isStringLiteralLikeNode(node)&&match.test(node.text);
  const local=(node:Node)=>facts.name(node,false).split('.').at(-1);
  const isExecutable=(input:Node):boolean=>{
    const value=facts.resolve(input);
    if(literal(value,systemdRun))return true;
    if(ast.isConditionalExpression(value))return isExecutable(value.whenTrue)||isExecutable(value.whenFalse);
    return ast.isCallExpression(value)&&local(value.expression)==='locate'&&Boolean(literal(value.arguments[0],systemdRun));
  };
  for(const call of facts.calls){
    const callee=local(call.expression),[command,args]=call.arguments;
    if(callee==='startTransientUnit'){
      rows.push(launchVector(facts,call.expression.end,command));continue;
    }
    const vector=launchVector(facts,call.expression.end,args);
    const launchFunction=facts.resolve(call.expression,false);
    const boundExec=ast.isCallExpression(launchFunction)&&ast.isPropertyAccessExpression(launchFunction.expression)&&
      launchFunction.expression.name.text==='bind'&&facts.name(launchFunction.expression.expression)==='process.execve';
    if(callee==='execve'||boundExec){
      if(command&&(isExecutable(command)||literal(vector.options[0],systemdRun)))rows.push(vector);
      continue;
    }
    if(!['spawn','spawnSync','spawnChild','execFile','execFileSync','activeCommand','observeCommand'].includes(callee??'')||!command)continue;
    const value=facts.resolve(command);
    // The top-level admit launcher forwards the located executable to runOnce.
    // The step runner likewise forwards StepScope.command's descriptor.
    const forwarded=facts.file==='tooling/gate/admit.ts'&&facts.code(value)==='launcher'||
      facts.file==='tooling/gate/run.mjs'&&facts.code(value)==='launch.command';
    if((forwarded||isExecutable(value))&&!literal(vector.options[0],/^--version$/))rows.push(vector);
  }
  for(const node of facts.ofKind(ast.SyntaxKind.PropertyAssignment)){
    if(!ast.isPropertyAssignment(node)||facts.code(node.name)!=='command'||!isExecutable(node.initializer))continue;
    const object=facts.parents.get(node);
    if(!object||!ast.isObjectLiteralExpression(object))continue;
    const parent=facts.parents.get(object);
    if(parent&&ast.isCallExpression(parent)&&facts.name(parent.expression)==='JSON.stringify')continue;
    rows.push(launchVector(facts,node.name.pos,objectField(facts,object,'args')));
  }
  for(const method of facts.ofKind(ast.SyntaxKind.StringLiteral)){
    if(!literal(method,/^StartTransientUnit$/))continue;
    const vector=facts.parents.get(method);
    if(vector&&ast.isArrayLiteralExpression(vector))rows.push({at:method.pos,options:vector.elements,method});
    if(vector&&ast.isCallExpression(vector)&&vector.arguments.some(argument=>argument===method))rows.push({at:method.pos,options:vector.arguments,method});
  }
  return rows;
}

function forwardsRankedScope(facts:SourceFacts,argument:Node):boolean{
  const {ast}=facts,value=facts.resolve(argument);
  const ranked=(node:Node)=>fromOwner(facts,facts.resolve(node),'rankedScopeArgs',placementOwner);
  if(ranked(value))return true;
  if(ast.isCallExpression(value)&&value.arguments.length===0){
    // Admit adds its own error context in an immediately invoked closure.
    const closure=facts.unwrap(value.expression);
    if(ast.isArrowFunction(closure)&&ast.isBlock(closure.body)){
      const returns=facts.within(closure.body,ast.SyntaxKind.ReturnStatement);
      return returns.length===1&&returns.some(row=>ast.isReturnStatement(row)&&row.expression&&ranked(row.expression));
    }
  }
  // Landing rerun assigns the vector in a try block and handles refusals.
  if(!ast.isIdentifier(value))return false;
  const enclosing=[...facts.ancestors(value)].find(ast.isFunctionDeclaration);
  if(!enclosing)return false;
  const writes=facts.within(enclosing,ast.SyntaxKind.BinaryExpression).filter(node=>ast.isBinaryExpression(node)&&
    node.operatorToken.kind===ast.SyntaxKind.EqualsToken&&ast.isIdentifier(node.left)&&node.left.text===value.text);
  return writes.length===1&&writes.some(node=>ast.isBinaryExpression(node)&&ranked(node.right));
}

/** A manager dependency and the receipt must name the same slice and
 * owner. Publication must be a preceding statement on the launch path. */
function publishedSlice(facts:SourceFacts,launch:Launch,owner:Node):boolean{
  const {ast}=facts,{method,options}=launch;
  if(!method)return false;
  const slice=options[options.indexOf(method)+2],sliceBinding=slice&&facts.binding(slice),ownerBinding=facts.binding(owner);
  if(!sliceBinding||!ownerBinding)return false;
  let child=method;
  for(const ancestor of facts.ancestors(method)){
    if(ast.isBlock(ancestor)){
      for(const row of ancestor.statements){
        if(row===child)break;
        if(!ast.isExpressionStatement(row)||!ast.isCallExpression(row.expression))continue;
        const call=row.expression,[published,boundTo,policy]=call.arguments;
        if(!fromOwner(facts,call,'registerRunTemporaryLaunch',temporaryOwner)||
          !published||facts.binding(published)!==sliceBinding||!boundTo||facts.binding(boundTo)!==ownerBinding)continue;
        const env=objectField(facts,policy,'env');
        if(facts.file!==placementOwner||env&&facts.code(env)==='policy.env')return true;
      }
    }
    child=ancestor;
  }
  return false;
}

/** A standalone runner constructs this environment locally. The ambient
 * process environment cannot supply its newly armed temporary to the root. */
function gateRootLaunchProblems(facts:SourceFacts):string[]{
  if(facts.file!=='tooling/gate/scopes/step-scope.ts')return [];
  const {ast}=facts;
  const gate=facts.ofKind(ast.SyntaxKind.ClassDeclaration).find(node=>ast.isClassDeclaration(node)&&node.name?.text==='GateScopes');
  const constructor=gate&&ast.isClassDeclaration(gate)?gate.members.find(ast.isConstructorDeclaration):undefined;
  const calls=constructor?facts.callsWithin(constructor).filter(call=>fromOwner(facts,call,'startBoundSlice',placementOwner)):[];
  const root=calls[0],args=root?.arguments,slice=args?.[0],owner=args?.[1],env=objectField(facts,args?.[2],'env');
  if(calls.length===1&&slice&&facts.code(slice)==='this.slice'&&owner&&
    fromOwner(facts,facts.resolve(owner),'requireOwnUnit',placementOwner)&&env&&
    facts.binding(env)?.kind==='parameter'&&facts.code(env)==='env')return [];
  return [`${facts.file}:${facts.line(root?.pos??constructor?.pos??0)}: gate root must start its exact slice and owner with the run's canonical environment so its bound-slice launch can publish the temporary receipt (#1587)`];
}

function consumes(facts:SourceFacts,launch:Launch,route:Route):boolean{
  const {ast}=facts;
  const {argument,options}=launch;
  const argumentText=argument&&facts.code(argument);
  const optionNames=options.map(option=>ast.isStringLiteralLikeNode(option)?option.text:undefined);
  const spread=options.flatMap(option=>ast.isSpreadElement(option)?[option.expression]:[]);
  const callFrom=(name:string,owner:string)=>spread.some(expression=>fromOwner(facts,facts.resolve(expression),name,owner)||
    // The probe and gate command build their own scopeArgs in affinity.ts.
    facts.file===owner&&ast.isCallExpression(expression)&&facts.name(expression.expression,false)===name);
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
      fromOwner(facts,call,'startBoundSlice',placementOwner));
  };
  const ownerOption=(property:string)=>{
    const value=optionValue('--property='+property+'=');
    return value&&facts.code(value)==='owner';
  };
  const sliceArgument=optionValue('--slice=');
  const constructor=[...facts.ancestors(sliceArgument??argument??facts.root)].find(ast.isClassDeclaration)
    ?.members.find(ast.isConstructorDeclaration);
  switch(route){
    case 'worker':return argumentText==='scope.argv';
    case 'worker-command':return argumentText==='worker.scope.argv';
    case 'binding':return callFrom('temporaryScopeBinding',temporaryOwner);
    case 'cpuset':return callFrom('scopeArgs','tooling/gate/affinity.ts');
    case 'slice':return Boolean(joinedSlice());
    case 'slice-with-owner':return Boolean(joinedSlice()&&ownerOption('BindsTo')&&ownerOption('After'));
    case 'slice-properties':return spread.some(expression=>{
      const value=facts.resolve(expression);
      return ast.isCallExpression(value)&&facts.name(value.expression,false).split('.').at(-1)==='bindsToProperties'&&
        value.arguments[0]&&publishedSlice(facts,launch,value.arguments[0]);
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
    case 'ranked':return spread.some(expression=>forwardsRankedScope(facts,expression));
    case 'step-supervisor':return Boolean(sliceArgument&&facts.code(sliceArgument)==='this.supervisorSlice'&&constructor&&
      facts.callsWithin(constructor).some(call=>fromOwner(facts,call,'startBoundSlice',placementOwner)&&
        call.arguments[0]&&facts.code(call.arguments[0])==='this.supervisorSlice'&&
        call.arguments[1]&&facts.code(call.arguments[1])==='this.slice'));
    case 'step-command':return argumentText==='launch.args';
    case 'admit-job':return Boolean(sliceArgument&&facts.code(sliceArgument)==='slice'&&facts.binding(sliceArgument)?.kind==='parameter'&&
      facts.calls.some(call=>facts.name(call.expression,false)==='runOnce'&&call.arguments[1]&&
        facts.calls.some(start=>fromOwner(facts,start,'startBoundSlice',placementOwner)&&start.end<call.pos&&
          start.arguments[0]&&facts.binding(start.arguments[0])===facts.binding(call.arguments[1]!))));
    case 'optional-worker':return Boolean(argument&&ast.isBinaryExpression(argument)&&
      argument.operatorToken.kind===ast.SyntaxKind.QuestionQuestionToken&&facts.code(argument.left)==='worker?.scope.argv');
  }
}

export function temporaryLaunchProblems(facts:SourceFacts):string[]{
  const {file,source}=facts;
  if(test(file)||file===RULE||file==='tooling/gate/test-timing-reviewed.ts')return [];
  const reviewed=[...(RAW_STARTS[file]??[])];
  const problem=(at:number)=>`${file}:${facts.line(at)}: systemd launch can carry run scratch without a checked binding; use a bound slice or temporaryScopeBinding and review the launch in ${RULE} (#1587)`;
  return [
    ...launches(facts).flatMap(launch=>{
      const route=reviewed.findIndex(candidate=>consumes(facts,launch,candidate));
      if(route>=0){reviewed.splice(route,1);return [];}
      return [problem(launch.at)];
    }),
    ...gateRootLaunchProblems(facts),
    ...[...source.matchAll(shellStart)].map(start=>problem(start.index!)),
  ];
}

/** A slice placement in `source` (at `file`, relative to the root) outside the reviewed placers. */
export function slicePlacementProblems(file: string, source: string): string[] {
  if (test(file) || file === RULE || file in PLACERS || !placement.test(source)) return [];
  return [`${file}: places work in a named slice; place it through bound-slice.ts's requirePlacement or startBoundSlice, account for the run temporary handoff, and list the file in ${RULE} (#1369, #1587)`];
}
