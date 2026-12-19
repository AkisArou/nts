// Test code runs a compiled program under its own CPU bound, never under a
// wall clock: `compiler/test-support/bounded_run.rs` owns that bound, its hang
// guard and the outcome it names. The gate runs dozens of test binaries side
// by side, so a wall deadline measures the machine's load rather than the
// program. Under coreutils `timeout 120`, a suite that needs six CPU seconds
// was killed in a wide check, and its unflushed, empty output was reported as
// a disagreement with node (#1668).
//
// What this refuses in test code: `Command::new` of coreutils `timeout`, by
// name or by path, raw strings included.
import {rustTestOnlyAttribute,rustTokens,type RustToken} from './rust-test-paths.ts';

const WALL_PROGRAM=/^r?#*"(?:(?:\/usr)?\/bin\/)?timeout"#*$/;

/** Problems in `file`: every test-code `Command::new("timeout")`. A
 * `testFile` is test code throughout; elsewhere only test-only items are. */
export function inspectRustWallBounds(file:string,source:string,testFile=false):string[]{
  const problems:string[]=[];
  function walk(tokens:readonly RustToken[],inTest:boolean):void{
    let pendingTest=false;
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
      if((inTest||pendingTest)&&!token.literal&&token.text==='new'&&tokens[i-1]?.text==='::'&&tokens[i-2]?.text==='Command'
        &&args?.text==='('&&args.children?.length===1&&args.children[0]!.literal&&WALL_PROGRAM.test(args.children[0]!.text))
        problems.push(`${file}:${source.slice(0,token.start).split('\n').length}: a wall-clock timeout measures the machine's load, not the program; run it through compiler/test-support/bounded_run.rs`);
      if(token.children&&!token.literal)walk(token.children,inTest||pendingTest);
      if(token.text===';'||token.text==='{')pendingTest=false;
    }
  }
  walk(rustTokens(source),testFile);
  return problems;
}
