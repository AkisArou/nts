// Test code writes an executable it will run only through the scratch owner
// (`compiler/test-support/scratch.rs`'s `write_executable`). A harness runs its
// cases as threads of one process: a sibling's child holds a copy of every
// descriptor open in that process until its exec, so a file written with an
// in-process descriptor can refuse to run with ETXTBSY (#1555). The owner
// writes it from a child process instead.
//
// What this refuses in test code: a file mode literal with an execute bit given
// to `Permissions::from_mode`, `PermissionsExt::set_mode` or
// `OpenOptionsExt::mode`; and `fs::copy` of a built executable
// (`CARGO_BIN_EXE_*`, `current_exe`), whose copy keeps the source's execute
// bits (the owner's form is `copy_executable`). A directory's search bits are
// made with `DirBuilderExt::mode` on a `DirBuilder` chain, which stays allowed.
// A copy whose destination is given execute bits afterwards is refused by the
// mode rule. An executable the owner made is never written again in its test
// (`fs::write`, `File::create`, `OpenOptions::open`, a `fs::copy` onto it): that
// rewrite holds a write descriptor to the inode the test then runs. A test
// that needs another executable asks the owner for a fresh path.
import {rustArgumentTokens,rustTestOnlyAttribute,rustTokens,type RustToken} from './rust-test-paths.ts';

const EXECUTE=0o111;
const MODE_CALLS=new Set(['from_mode','set_mode','mode']);

/** Source text of tokens, literals blanked; adjacent tokens stay joined. */
function text(tokens:readonly RustToken[]):string{
  let out='',previous:RustToken|undefined;
  for(const token of tokens){
    if(previous&&previous.end!==token.start)out+=' ';
    out+=token.literal?' ':token.children?token.text+text(token.children)+({'(':')','[':']','{':'}'}[token.text]??''):token.text;
    previous=token;
  }
  return out;
}

/** Integer literals in an argument list that grant an execute bit. A literal
 * under `!` is a mask that clears bits, never one that grants them. */
export function executeModeLiterals(source:string):number[]{
  const found:number[]=[];
  for(const match of source.matchAll(/(!\s*)?(?<![\w.])(0o[0-7_]+|0x[\da-fA-F_]+|0b[01_]+|\d[\d_]*)(?:[iu](?:8|16|32|64|128|size))?(?![\w.])/g)){
    if(match[1])continue;
    const digits=match[2]!.replaceAll('_','');
    const value=digits.startsWith('0o')?parseInt(digits.slice(2),8):digits.startsWith('0x')?parseInt(digits.slice(2),16):digits.startsWith('0b')?parseInt(digits.slice(2),2):parseInt(digits,10);
    if(value&EXECUTE)found.push(value);
  }
  return found;
}

/** Whether tokens name a built executable: `env!("CARGO_BIN_EXE_*")`,
 * `current_exe()` or a binding to one. */
function builtExecutable(tokens:readonly RustToken[],executables:ReadonlySet<string>):boolean{
  return tokens.some(token=>token.literal&&/^"CARGO_BIN_EXE_/.test(token.text)
    ||!token.literal&&(token.text==='current_exe'||executables.has(token.text))
    ||!!token.children&&builtExecutable(token.children,executables));
}

const OWNER_TARGETS:Record<string,number>={write_executable:0,copy_executable:1};

/** The `fn` body's rewrites of a path the owner made executable. Paths are
 * compared by their argument's source text, references dropped. */
function ownedRewrites(source:string,body:readonly RustToken[]):number[]{
  const key=(arg:readonly RustToken[]|undefined)=>arg?.length?source.slice(arg[0]!.start,arg.at(-1)!.end).replace(/\s+/g,'').replace(/^&+/,''):undefined;
  const calls:{token:RustToken;name:string;scope:string|undefined;args:RustToken[][]}[]=[];
  const visit=(tokens:readonly RustToken[])=>{
    for(let i=0;i<tokens.length;i++){
      const token=tokens[i]!,args=tokens[i+1];
      if(!token.literal&&args?.text==='('&&args.children)
        calls.push({token,name:token.text,scope:tokens[i-1]?.text==='::'?tokens[i-2]?.text:tokens[i-1]?.text==='.'?'.':undefined,args:rustArgumentTokens(args.children)});
      if(token.children&&!token.literal)visit(token.children);
    }
  };visit(body);
  const owned=new Set(calls.flatMap(call=>call.name in OWNER_TARGETS?[key(call.args[OWNER_TARGETS[call.name]!])??'']:[]).filter(Boolean));
  return calls.filter(call=>{
    const target=call.name==='write'&&call.scope==='fs'?call.args[0]
      :call.name==='create'&&call.scope==='File'?call.args[0]
      :call.name==='open'&&call.scope==='.'?call.args[0]
      :call.name==='copy'&&call.scope==='fs'?call.args[1]:undefined;
    const path=key(target);
    return path!==undefined&&owned.has(path);
  }).map(call=>call.token.start);
}

export function inspectRustExecutableWrites(file:string,source:string,testFile=false):string[]{
  const problems=new Map<number,string>();
  const report=(at:number)=>problems.set(at,`${file}:${source.slice(0,at).split('\n').length}: a test writing an executable in-process can be busy (ETXTBSY) when a sibling test spawns; use scratch::write_executable`);
  function walk(tokens:readonly RustToken[],inTest:boolean,inherited:ReadonlySet<string>=new Set()):void{
    let pendingTest=false,statement=0;
    const executables=new Set(inherited);
    // A `let` bound to a DirBuilder chain names a directory builder; one
    // bound to a built executable's path names that executable.
    const builders=new Set<string>();
    for(let i=0;i<tokens.length;i++)if(tokens[i]!.text==='let'){
      let end=i+1;while(end<tokens.length&&tokens[end]!.text!==';')end++;
      const binding=tokens.slice(i+1,end),name=binding.find(part=>part.text!=='mut');
      if(name&&binding.some(part=>part.text==='DirBuilder'))builders.add(name.text);
      if(name&&builtExecutable(binding,executables))executables.add(name.text);
    }
    for(let i=0;i<tokens.length;i++){
      const token=tokens[i]!;
      if(token.text==='#'){
        const inner=tokens[i+1]?.text==='!',attribute=tokens[i+(inner?2:1)];
        if(attribute?.text==='['&&attribute.children){
          if(rustTestOnlyAttribute(attribute.children)){if(inner)inTest=true;else pendingTest=true;}
          i+=inner?2:1;continue;
        }
      }
      const args=tokens[i+1];
      if((inTest||pendingTest)&&!token.literal&&MODE_CALLS.has(token.text)&&args?.text==='('&&args.children
        &&(token.text!=='mode'||tokens[i-1]?.text==='.')
        &&executeModeLiterals(text(args.children)).length
        &&!(token.text==='mode'&&(builders.has(tokens[i-2]?.text??'')||tokens.slice(statement,i).some(part=>part.text==='DirBuilder'))))
        report(token.start);
      if((inTest||pendingTest)&&token.text==='copy'&&tokens[i-1]?.text==='::'&&tokens[i-2]?.text==='fs'
        &&args?.text==='('&&args.children&&builtExecutable(args.children.slice(0,Math.max(0,args.children.findIndex(part=>part.text===','))),executables))
        report(token.start);
      if((inTest||pendingTest)&&token.text==='fn'){
        let body=i+1;while(body<tokens.length&&!(tokens[body]!.text==='{'&&tokens[body]!.children)&&tokens[body]!.text!==';')body++;
        const block=tokens[body];
        if(block?.text==='{'&&block.children)for(const at of ownedRewrites(source,block.children))report(at);
      }
      if(token.children&&!token.literal)walk(token.children,inTest||pendingTest,executables);
      if(token.text===';'||token.text==='{'){pendingTest=false;statement=i+1;}
    }
  }
  walk(rustTokens(source),testFile);
  return [...problems.values()];
}
