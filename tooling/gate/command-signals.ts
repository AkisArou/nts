// Process signals have one policy owner. Libraries register named resources.
import type {Node} from 'typescript/ast';
import {posix} from 'node:path';
import {SourceFacts} from './source-facts.ts';
import {commandAfterPrefixes,shellCommands,type ShellCommands} from './shell-commands.ts';

export const COMMAND_SIGNAL_OWNER='tooling/differential/command-entry/main.ts';
const methods=new Set(['on','once','addListener','prependListener','prependOnceListener']);

/** A process or events name, through aliases, imports, globals and bind; a
 * local binding that is not the real process resolves to nothing. */
function processName(facts:SourceFacts,input:Node,seen=new Set<Node>()):string|undefined{
  const ast=facts.ast,node=facts.unwrap(input);if(seen.has(node))return;seen.add(node);
  if(ast.isIdentifier(node)){
    const binding=facts.binding(node);
    if(binding){
      if(binding.kind!=='value')return;
      const base=processName(facts,binding.value,seen);return base&&(binding.member?base+'.'+binding.member:base);
    }
    const imported=facts.importNames.get(node.text);
    if(imported)return imported.replace(/^(process|events)\.default$/,'$1');
    return ['process','global','globalThis','require'].includes(node.text)?node.text:undefined;
  }
  if(ast.isPropertyAccessExpression(node)){
    const base=processName(facts,node.expression,seen);
    return base?`${base}.${node.name.text}`.replace(/^(global|globalThis)\.process/,'process'):undefined;
  }
  if(ast.isElementAccessExpression(node)&&node.argumentExpression){
    const base=processName(facts,node.expression,seen),key=facts.resolve(node.argumentExpression,false);
    return base?`${base}.${ast.isStringLiteralLikeNode(key)?key.text:'<dynamic>'}`.replace(/^(global|globalThis)\.process/,'process'):undefined;
  }
  if(ast.isCallExpression(node)){
    const called=processName(facts,node.expression,seen);
    if(called?.endsWith('.bind'))return called.slice(0,-5);
    if(called==='require'&&node.arguments[0]){
      const module=facts.resolve(node.arguments[0],false);
      if(ast.isStringLiteralLikeNode(module)&&/^(?:node:)?(?:process|events)$/.test(module.text))return module.text.replace(/^node:/,'');
    }
  }
  return;
}

/** Borrow the shared lexical facts; path-shaped fixture strings are data.
 * Unknown event names cannot certify that a call excludes process signals. */
export function inspectCommandSignals(facts:SourceFacts):string[]{
  if(facts.file===COMMAND_SIGNAL_OWNER)return [];
  const ast=facts.ast,problems:string[]=[];
  const entryMethod=(node:Node,method:string):boolean=>{
    const called=facts.name(node),suffix='.'+method;
    return called.endsWith(suffix)&&posix.normalize(posix.join(posix.dirname(facts.file),called.slice(0,-suffix.length)))===COMMAND_SIGNAL_OWNER;
  };
  const ownsResources=facts.calls.some(call=>entryMethod(call.expression,'registerCommandCloser'));
  if(ownsResources&&facts.calls.some(call=>entryMethod(call.expression,'exitCommand'))){
    for(const node of facts.ofKind(ast.SyntaxKind.CatchClause)){
      if(!ast.isCatchClause(node))continue;
      const variable=node.variableDeclaration?.name,first=node.block.statements[0];
      let safe=false;
      if(variable&&ast.isIdentifier(variable)&&first&&ast.isIfStatement(first)&&ast.isCallExpression(first.expression)){
        const call=first.expression,arg=call.arguments[0],body=first.thenStatement;
        const thrown=ast.isBlock(body)?body.statements[0]:body;
        safe=entryMethod(call.expression,'isCommandExit')&&arg!==undefined&&ast.isIdentifier(arg)&&arg.text===variable.text
          &&thrown!==undefined&&ast.isThrowStatement(thrown)&&thrown.expression!==undefined&&ast.isIdentifier(thrown.expression)&&thrown.expression.text===variable.text;
      }
      if(!safe)problems.push(`${facts.file}:${facts.line(node.pos)}: a resource-owning exitCommand entry must rethrow isCommandExit before classifying a caught error`);
    }
  }
  const name=(input:Node):string|undefined=>processName(facts,input);
  const receiver=(input:Node):Node|undefined=>{
    const node=facts.unwrap(input);
    return ast.isPropertyAccessExpression(node)||ast.isElementAccessExpression(node)?node.expression:undefined;
  };
  const bound=(input:Node,seen=new Set<Node>()):readonly Node[]=>{
    const node=facts.resolve(input,false);if(seen.has(node))return [];seen.add(node);
    if(ast.isCallExpression(node)&&name(node.expression)?.endsWith('.bind')){
      const target=receiver(node.expression);
      return [...(target?bound(target,seen):[]),...node.arguments.slice(1)];
    }
    return [];
  };
  for(const call of facts.calls){
    let called=name(call.expression),target:Node=call.expression,args:readonly Node[]=call.arguments;
    if(called?.endsWith('.call')){called=called.slice(0,-5);target=receiver(target)??target;args=args.slice(1);}
    else if(called?.endsWith('.apply')){
      called=called.slice(0,-6);target=receiver(target)??target;
      const list=args[1]&&facts.resolve(args[1],false);
      args=list&&ast.isArrayLiteralExpression(list)?list.elements:[];
    }
    args=[...bound(target),...args];
    if(ownsResources&&called==='process.exit'){
      problems.push(`${facts.file}:${facts.line(call.pos)}: process.exit bypasses command resources; use the command entry's exitCommand transfer`);continue;
    }
    let event:Node|undefined,relevant=false;
    if(called?.startsWith('process.')){
      const method=called.slice('process.'.length);
      if(methods.has(method)||method==='<dynamic>'){event=args[0];relevant=true;}
    }else if((called==='events.on'||called==='events.once')&&args[0]&&name(args[0])==='process'){
      event=args[1];relevant=true;
    }
    if(!relevant)continue;
    const value=event&&facts.resolve(event,false),literal=value&&ast.isStringLiteralLikeNode(value)?value.text:undefined;
    if(literal!==undefined&&!literal.startsWith('SIG'))continue;
    problems.push(`${facts.file}:${facts.line(call.pos)}: process signal ${literal??'<dynamic>'} must be owned by ${COMMAND_SIGNAL_OWNER}: ${facts.code(call).replace(/\s+/g,' ').slice(0,240)}`);
  }
  return problems;
}

// Signals sent to another process have one owner (#1288). On 2026-12-01 a test
// fixture's `process.kill(process.ppid,'SIGKILL')` ran after its parent had
// died; its parent was then the systemd user manager, and every session ended.
export const SIGNAL_SEND_OWNER='tooling/gate/process-group.ts';
/** This audit's own mutation inputs: planted sends, inspected, never run. */
const SIGNAL_SEND_INPUTS=new Set(['tooling/gate/command-signals.test.ts']);
const KILLERS=new Set(['kill','pkill','killall']);
// Units whose processes include the user manager or a session. Every slice
// outside the gate's own nts-* slices is one (app.slice holds tmux and every
// agent), so a new user slice cannot slip through.
const PROTECTED_UNIT=/^(?:init\.scope|user@.*|session-.*\.scope|(?!nts-).*\.slice)$/;
// A shell kill reaches `$$`, `$!`, or a variable the same script assigned
// from `$!` (a child it started), or that child's group.
const SHELL_TARGET=/^-?\$(?:\{([A-Za-z_][A-Za-z0-9_]*|\$|!)\}|([A-Za-z_][A-Za-z0-9_]*|\$|!))$/;
const ASSIGNED=/(?:^|[\s;&|(])([A-Za-z_][A-Za-z0-9_]*)=("[^"\n]*"|'[^'\n]*'|[^\s;&|)]*)/gm;
const CHILD=new Set(['$!','"$!"','${!}','"${!}"']);
/** Variables that hold a child this script started: assigned from `$!`, and
 * never assigned anything else but empty, wherever the assignment is (flow
 * and function scope are not followed, so any other value refuses). */
function capturedChildren(source:string):Set<string>{
  const values=new Map<string,string[]>();
  for(const [,name,value] of source.matchAll(ASSIGNED))values.set(name!,[...values.get(name!)??[],value!]);
  return new Set([...values].filter(([,list])=>list.some(value=>CHILD.has(value))&&list.every(value=>CHILD.has(value)||value===''||value==='""'||value==="''")).map(([name])=>name));
}
const PARENT_LITERAL=/\bkill\b[\s\S]*\bppid\b|\bppid\b[\s\S]*\bkill\b/i;
const SPAWNS=/(?:^|\.)(?:spawn|spawnSync|execFile|execFileSync|exec|execSync|fork)$|[sS]pawn/;

/** Sends outside the owner may only signal this process itself
 * (`process.kill(process.pid, …)`) or probe a PID with a literal 0. Any other
 * reach of process.kill, a spawned kill binary, a shell kill of anything but
 * `$$` or a captured child, a stop of a manager unit, and a local `process`
 * that is not the real one are refused, naming the owner. */
export function inspectSignalSends(facts:SourceFacts,offset=0):string[]{
  if(facts.file===SIGNAL_SEND_OWNER||SIGNAL_SEND_INPUTS.has(facts.file))return [];
  const ast=facts.ast,problems:string[]=[];
  if(!/kill|systemctl/.test(facts.source))return problems;
  const refuse=(node:Node,why:string)=>problems.push(`${facts.file}:${offset+facts.line(node.pos)}: ${why}; signals to another process go through ${SIGNAL_SEND_OWNER}: ${facts.code(node).replace(/\s+/g,' ').slice(0,240)}`);
  const name=(node:Node)=>processName(facts,node);
  // A literal's text; a template's with each unresolved substitution as a
  // placeholder word, which no kill target accepts.
  const text=(node:Node):string|undefined=>{
    if(ast.isStringLiteralLikeNode(node))return node.text;
    if(!ast.isTemplateExpression(node))return;
    return node.head.text+node.templateSpans.map(span=>{const value=facts.resolve(span.expression,false);
      return (ast.isStringLiteralLikeNode(value)||ast.isNumericLiteral(value)?value.text:'__fixture_expression')+span.literal.text;}).join('');
  };
  const declaration=(node:Node):boolean=>{
    const parent=facts.parents.get(node);if(!parent)return false;
    if((ast.isPropertyAccessExpression(parent)||ast.isPropertyAssignment(parent)||ast.isPropertyDeclaration(parent)||ast.isMethodDeclaration(parent)
      ||ast.isVariableDeclaration(parent)||ast.isParameterDeclaration(parent)||ast.isFunctionDeclaration(parent)||ast.isClassDeclaration(parent))&&parent.name===node)return true;
    return ast.isBindingElement(parent)||ast.isImportSpecifier(parent)||ast.isImportClause(parent)||ast.isNamespaceImport(parent)||ast.isExportSpecifier(parent);
  };
  // A local `process` must be the real one, so `process.pid` means this
  // process. Only a module that can name kill can signal through one.
  for(const node of facts.ofKind(ast.SyntaxKind.Identifier)){
    if(!ast.isIdentifier(node)||node.text!=='process'||!declaration(node))continue;
    const parent=facts.parents.get(node)!;
    if(ast.isPropertyAccessExpression(parent)||ast.isPropertyAssignment(parent)||ast.isPropertyDeclaration(parent)||ast.isMethodDeclaration(parent))continue;
    if(ast.isBindingElement(parent)&&parent.propertyName===node)continue;
    if(ast.isImportClause(parent)||ast.isNamespaceImport(parent)||ast.isImportSpecifier(parent)){if(name(node)==='process')continue;}
    else if(ast.isVariableDeclaration(parent)&&parent.initializer&&name(parent.initializer)==='process')continue;
    refuse(parent,'a local binding named process is not the real process');
  }
  for(const node of facts.ofKinds(ast.SyntaxKind.Identifier,ast.SyntaxKind.PropertyAccessExpression,ast.SyntaxKind.ElementAccessExpression)){
    if(declaration(node)||name(node)!=='process.kill')continue;
    const parent=facts.parents.get(node);
    if(!parent||!ast.isCallExpression(parent)||parent.expression!==node){refuse(parent??node,'process.kill is used as a value');continue;}
    const [target,signal]=parent.arguments,probe=signal&&facts.unwrap(signal);
    if(probe&&ast.isNumericLiteral(probe)&&probe.text==='0')continue;
    const self=target&&facts.unwrap(target);
    if(self&&(ast.isPropertyAccessExpression(self)||ast.isElementAccessExpression(self))&&name(self)==='process.pid')continue;
    refuse(parent,'process.kill aims at another process');
  }
  for(const call of facts.calls){
    const called=facts.name(call.expression),dynamic=ast.isElementAccessExpression(facts.unwrap(call.expression))&&name(call.expression)==='process.<dynamic>';
    if(dynamic){refuse(call,'a dynamic process member call cannot be certified');continue;}
    const first=call.arguments[0]&&facts.resolve(call.arguments[0],false),command=first&&text(first);
    if(command===undefined)continue;
    // A shell command line: every command in it, prefixes walked.
    if(/(?:^|\.)(?:exec|execSync)$/.test(called)){for(const problem of shellSignalProblems(command))refuse(call,problem);continue;}
    // An argv: the command behind any prefixes (env, timeout, setsid, …).
    for(const argument of call.arguments.slice(1)){
      const list=facts.resolve(argument,false);if(!ast.isArrayLiteralExpression(list))continue;
      const argv=[command,...list.elements.map(element=>text(facts.resolve(element,false)))],{at}=commandAfterPrefixes(argv.map(word=>word??''));
      const run=argv[at]?.split('/').at(-1);
      if(SPAWNS.test(called)&&run!==undefined&&KILLERS.has(run))refuse(call,`a spawned ${run} binary`);
      else if(run==='systemctl')for(const problem of systemctlProblems(argv.slice(at+1)))refuse(call,problem);
    }
    if(SPAWNS.test(called)&&KILLERS.has(command.split('/').at(-1)!)&&!call.arguments.slice(1).some(argument=>ast.isArrayLiteralExpression(facts.resolve(argument,false))))
      refuse(call,`a spawned ${command} binary`);
  }
  // A fixture's text that kills a parent, wherever it ends up running; a
  // template keeps its substitutions' source, so `${process.ppid}` counts.
  for(const node of facts.ofKinds(ast.SyntaxKind.StringLiteral,ast.SyntaxKind.NoSubstitutionTemplateLiteral,ast.SyntaxKind.TemplateExpression)){
    const text=ast.isTemplateExpression(node)?facts.code(node):(node as import('typescript/ast').StringLiteral).text;
    for(const line of text.split('\n'))if(PARENT_LITERAL.test(line)){refuse(node,'a fixture string kills a parent');break;}
  }
  return problems;
}

/** Shell commands: `kill` only of `$$`, `$!` or a variable the script
 * assigned from `$!` (never `$PPID`, another variable, a literal or a
 * substitution), no pkill or killall, and no systemctl kill or stop of a
 * manager unit or a slice outside nts-*. */
export function inspectShellSignalSends(file:string,source:string,shell:ShellCommands,offset=0):string[]{
  if(SIGNAL_SEND_INPUTS.has(file))return [];
  const problems:string[]=[],captured=capturedChildren(source);
  for(const command of shell.commands)for(const problem of commandSignalProblems(command.name,command.args.map(word=>word.dynamic&&!word.value?undefined:word.value),captured))
    problems.push(`${file}:${offset+source.slice(0,command.start).split('\n').length}: ${problem}; signals to another process go through ${SIGNAL_SEND_OWNER}: ${source.slice(command.start,command.end).replace(/\s+/g,' ').slice(0,240)}`);
  return problems;
}
function shellSignalProblems(text:string):string[]{
  const captured=capturedChildren(text);
  return shellCommands(text).commands.flatMap(command=>commandSignalProblems(command.name,command.args.map(word=>word.dynamic&&!word.value?undefined:word.value),captured));
}
function shellTargetProblem(word:string|undefined,captured:ReadonlySet<string>):string|undefined{
  if(word===undefined)return 'kill aims at a substituted PID, not this shell or a child it captured';
  const match=SHELL_TARGET.exec(word),variable=match&&(match[1]??match[2]);
  if(variable==='$'||variable==='!')return;
  if(variable&&captured.has(variable))return;
  return variable?`kill aims at $${variable}, which this script did not assign from $!`:`kill aims at ${JSON.stringify(word)}, not this shell or a child it captured`;
}
function commandSignalProblems(name:string,words:readonly (string|undefined)[],captured:ReadonlySet<string>):string[]{
  // The command behind any prefixes (env, timeout, nohup, setsid, xargs, sudo, …).
  const line=[name,...words],{at,prefixes}=commandAfterPrefixes(line.map(word=>word??''));
  const command=line[at];if(command===undefined)return [];
  const args=line.slice(at+1),base=command.split('/').at(-1)!;
  if(base==='pkill'||base==='killall')return [`${base} signals processes found by search`];
  if(base==='systemctl')return systemctlProblems(args);
  if(base!=='kill')return [];
  if(prefixes.includes('xargs'))return ['kill takes its targets from xargs input, not this shell or a child it captured'];
  const problems:string[]=[];let signalled=false,targets=false;
  for(let i=0;i<args.length;i++){
    const word=args[i];
    if(!targets&&word==='--'){targets=true;continue;}
    // Signal 0 only probes that a PID exists; it sends nothing.
    if(!targets&&(word==='-s'||word==='-n'||word==='--signal')){if(args[i+1]==='0')return [];i++;signalled=true;continue;}
    if(!targets&&word!==undefined&&word.startsWith('-')&&!signalled&&args.length>i+1){if(word==='-0')return [];signalled=true;continue;}
    if(!targets&&(word==='-l'||word==='-L'))return [];
    const problem=shellTargetProblem(word,captured);if(problem)problems.push(problem);
  }
  return problems;
}
function systemctlProblems(words:readonly (string|undefined)[]):string[]{
  const verb=words.findIndex(word=>word==='kill'||word==='stop');
  if(verb<0)return [];
  // An option starts with '-'; `-.slice` is the root slice, a unit.
  return words.slice(verb+1).filter((word):word is string=>word!==undefined&&(!word.startsWith('-')||word==='-.slice')&&PROTECTED_UNIT.test(word))
    .map(unit=>`systemctl ${words[verb]} of ${unit}, which holds the user manager, a session or work outside nts-*`);
}
