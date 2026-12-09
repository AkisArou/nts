// The recorded and wide gate routes share one terminal receipt owner. A
// directory can finish comparison or stop during setup, so its completed
// observations and its instrument receipt have separate private paths.
import {existsSync,readFileSync,rmSync} from "node:fs";
import {homedir} from "node:os";
import {join} from "node:path";
import {fileURLToPath} from "node:url";
import {runAsCommand} from "../differential/command-entry/main.ts";
import {ENVIRONMENT_CONTEXT} from "../differential/oracle-seal/main.ts";
import {assignOwnedValues} from "../gate/environment-values.ts";
import {childTemporary} from "../gate/host-environment.ts";
import {PhaseSequence} from "../gate/phase-sequence.ts";
import {readStepInstrument} from "../gate/step-result.ts";
import {environment} from "./project.ts";
import {recordedCensusLog} from "./recorded-log.ts";
import {publishRun,reconcileRun,runEvidence,type RunEvidence} from "../conformance/terminal-verdict.ts";

const ENTRY=fileURLToPath(new URL("./conformance262.ts",import.meta.url));
const SLICES=[
  ["test/language","language"],["test/built-ins","builtins"],["test/annexB","annexb"],
  ["test/staging","staging"],["test/harness","harness"],
] as const;

function stepName(mode:string,backend:string,selection:readonly string[]):string{
  if(mode==="--check")return `test262-census-${backend}`;
  if(backend!=="c")return `test262-${backend}`;
  if(selection.length===1&&selection[0]==="language")return "test262-cases";
  if(selection.length===1&&selection[0]==="builtins")return "test262-builtins-cases";
  return "test262-rest-cases";
}

runAsCommand(import.meta.url,async()=>{
  const [mode,backend,slots,...selection]=process.argv.slice(2);
  if((mode!=="--recorded"&&mode!=="--check")||!backend||!slots)
    throw Error("usage: step262.ts --recorded|--check <backend> <jobs> [<slice>|results/test262/<backend>/<slice>.tsv ...]");
  const records=SLICES.map(([under,slice])=>({under,slice,record:`results/test262/${backend}/${slice}.tsv`}));
  const selected=new Set<string>();
  for(const input of selection){
    const match=records.find(({record,slice})=>record===input||slice===input);
    if(!match)throw Error(`unknown test262 record for ${backend}: ${input}`);
    if(selected.has(match.slice))throw Error(`repeated test262 record: ${input}`);
    selected.add(match.slice);
  }
  const slices=selected.size?records.filter(({slice})=>selected.has(slice)):records;
  // **A gate step, not a standalone tool.** It hands each directory its step
  // identity, which only a gate's canonical environment may own: outside one
  // the census's oracle preparation refuses it after selecting every case, and
  // the directory delivers nothing (#1502). Refuse here instead, and name the
  // route that runs a record by hand.
  if(!process.env[ENVIRONMENT_CONTEXT]){
    console.log(`  REFUSED: step262.ts runs a gate step and needs the gate's environment (${ENVIRONMENT_CONTEXT}); outside a gate, run each record with conformance262.ts:`);
    for(const {under,record} of slices)
      console.log(`    node tooling/census/conformance262.ts --backend ${backend} --under ${under} ${mode} ${record}`);
    return 2;
  }
  if(!existsSync("third_party/test262/.git")){
    console.log("  SKIP: no test262 checkout, so this says nothing; tooling/bootstrap/bootstrap.sh clones it");
    return 77;
  }
  const parent=environment();
  const {dir,env}=childTemporary(parent,join(homedir(),".cache/nts/conformance262"),"test262-step-");
  const phases=new PhaseSequence("test262 directories");
  const evidence=runEvidence();
  const failed:string[]=[],unreportedKills:string[]=[],missingEvidence:string[]=[];
  const jobs=String(Math.min(8,Number(slots)));
  const step=stepName(mode,backend,slices.map(({slice})=>slice));
  try{
    for(const {under,slice,record} of slices){
      const comparison=join(dir,`${slice}.comparison.json`),receipt=join(dir,`${slice}.instrument.json`);
      const own={...env};
      assignOwnedValues(own,{
        NTS_GATE_STEP:step,NTS_GATE_STEP_ATTEMPT:comparison,NTS_GATE_STEP_RESULT:receipt,
        NTS_BIN:env.NTS_BIN??"target/release/nts",
      });
      const args=[ENTRY,"--backend",backend,"--under",under,mode,record,"--jobs",jobs,"--step-evidence",comparison];
      if(mode==="--check"&&env.NTS_GATE_RUN_DIR)
        args.push("--report",join(env.NTS_GATE_RUN_DIR,"test262-census",backend,`${slice}.json`));
      console.log(`  ${under} on ${backend}${mode==="--check"?", whole":""}, against ${record}:`);
      const result=await phases.run(process.execPath,args,{env:own,capture:mode==="--recorded"});
      if(result.stopped)return 2;
      const recorded=mode==="--recorded"&&backend==="c"
        ? recordedCensusLog(result.stdout+"\n"+result.stderr,result.status??2)
        : undefined;
      if(recorded){
        if(recorded.lines.length)console.log(recorded.lines.join("\n"));
      }else{
        process.stdout.write(result.stdout);
        process.stderr.write(result.stderr);
      }
      try{
        const directory:RunEvidence|undefined=existsSync(comparison)?JSON.parse(readFileSync(comparison,"utf8")):undefined;
        if(directory){
          evidence.failures.push(...directory.failures);
          evidence.holds.push(...directory.holds);
          evidence.instruments.push(...directory.instruments.map(receipt=>({...receipt,reason:`${under}: ${receipt.reason}`})));
        }
        const instrument=readStepInstrument(receipt,step,comparison);
        if(instrument){
          const {kind,reason}=instrument;
          switch(kind){
            case "case-budget": evidence.failures.push({kind,subject:under,reason}); break;
            case "completed-regression": throw Error("expected completed-failure records from the directory");
            case "hung": case "runaway": evidence.holds.push({kind,path:under,reason}); break;
            default: evidence.instruments.push({kind,reason:`${under}: ${reason}`});
          }
        }else if(result.signal==="SIGKILL")unreportedKills.push(under); // The gate owns kernel OOM attribution.
        else if(result.error||result.signal)evidence.instruments.push({kind:"tooling-setup",reason:`${under}: ${result.error??result.signal}`});
        else if(!directory)missingEvidence.push(under);
        else if(result.status!==reconcileRun(directory).status)
          evidence.instruments.push({kind:"tooling-cleanup",reason:`${under}: directory exit ${result.status} disagreed with its completed evidence`});
      }catch(error){
        evidence.instruments.push({kind:"tooling-setup",reason:`${under}: ${String(error)}`});
      }
      const missingCount=!recorded&&mode==="--recorded"&&result.status===0&&!/^  pass-count: [0-9]+$/m.test(result.stdout);
      if(result.status===0&&(recorded?.status||missingCount)){
        evidence.failures.push({kind:"census-reconciliation",subject:under,
          reason:recorded?recorded.lines.filter(line=>/^  no .* line:/.test(line)).join("\n"):"no pass-count line: the run measured nothing, which is not zero"});
      }
      if(recorded?.status||missingCount||result.status!==0)failed.push(under);
    }
  }finally{
    phases.end();
    try{rmSync(dir,{recursive:true,force:true});}
    catch(error){evidence.instruments.push({kind:"tooling-cleanup",reason:String(error)});}
  }
  if(failed.length)console.log(`  not held to their records on ${backend}: ${failed.join(" ")}`);
  if(unreportedKills.length){
    if(!evidence.failures.length&&!evidence.instruments.length)return 137;
    for(const under of unreportedKills)evidence.instruments.push({kind:"tooling-setup",reason:`${under}: stopped by SIGKILL`});
  }
  for(const under of missingEvidence)evidence.instruments.push({kind:"tooling-setup",reason:`${under}: directory did not publish observations`});
  const terminal=publishRun(evidence,parent);
  if(terminal.reason)console.log(terminal.reason);
  return terminal.status;
});
