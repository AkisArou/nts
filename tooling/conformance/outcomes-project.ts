import {dataDirectory} from "../gate/reader-inputs/main.ts";
import {gitArguments} from "../gate/git-arguments/main.ts";
// An outcomes fixture as a compilable project: the one definition of how
// `tests/outcomes/<name>` becomes something `nts` can read.
//
// Shared by `outcomes-check.ts`, which builds and runs it, and
// `integrity.ts`, which reads its listings. A fixture's `main.ts` calls
// `observe` and `done` from `outcomes-harness.ts` and does not typecheck
// without it, so two tools deriving the project separately would be two
// derivations of the program the fixture means -- the kind that drift.

import { spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import {sourceAssetPath} from "../differential/oracle-runtime.ts";
import type {OracleFilesystem} from "../differential/oracle-filesystem.ts";

export const OUTCOMES = fileURLToPath(dataDirectory(new URL("../../tests/outcomes/",import.meta.url)));
export const OUTCOME_ORACLE_PRELOADS=Object.freeze([fileURLToPath(new URL('./outcomes-node-preload.ts',import.meta.url))]);
const OUTCOME_OPTIONS=fileURLToPath(new URL("../../tsconfig.fixtures.json",import.meta.url));
const OUTCOME_HARNESS=fileURLToPath(new URL("./outcomes-harness.ts",import.meta.url));
export const OUTCOME_HARNESS_INPUTS=[fileURLToPath(import.meta.url),OUTCOME_OPTIONS,OUTCOME_HARNESS,...OUTCOME_ORACLE_PRELOADS];

/**
 * How a fixture reaches the runtime's own sources: `@nts/runtime/<path>` is
 * `runtime/<path>` in this repository, on both sides -- a tsconfig `paths`
 * entry for nts, and a resolve hook in `outcomes-node-preload.ts` for node.
 * One definition, so the two cannot drift.
 *
 * It exists for guards on runtime *internals*, which no other instrument
 * compares against node: the compiled axis runs a module's own tests, and an
 * internal like `validateObject` is nobody's module. Two such functions gave
 * wrong answers for weeks until 7f7bf5340.
 */
export const RUNTIME_SPECIFIER = "@nts/runtime/";
// A resolver anchor, not a population: each fixture's imports select its
// runtime sources. This helper never enumerates the whole runtime tree.
export const RUNTIME_ROOT = join(fileURLToPath(new URL("../..",import.meta.url)), "runtime");
export const outcomeSourceAssets=(root=RUNTIME_ROOT)=>[
  {root:join(root,'node'),depth:1,name:'bindings.node.mjs'},
  {root,depth:1,name:'bindings.node.mjs'},
];
export const outcomeBindingPath=(source:string,root=RUNTIME_ROOT)=>sourceAssetPath(source,outcomeSourceAssets(root));

/**
 * Every fixture's name, sorted: the ones git tracks, where this is a checkout.
 * A gate tree reused across commits keeps a fixture directory a later commit
 * does not have -- its ignored node_modules survive the clean -- and reading it
 * failed blockers-check with ENOENT (2026-10-14); this is the same listing.
 */
export const outcomeFixtures = (directory = OUTCOMES) => {
  if (!existsSync(directory)) return [];
  const listed = spawnSync("git", gitArguments(["ls-files", "-z", "--", "."]), { cwd: directory, encoding: "utf8" });
  const tracked = listed.status === 0 ? new Set(listed.stdout.split("\0").filter(Boolean).map((p) => p.split("/")[0])) : null;
  return readdirSync(directory, { withFileTypes: true })
    .filter((e) => e.isDirectory() && (tracked === null || tracked.has(e.name)))
    .map((e) => e.name)
    .sort();
};

/** `check` when the fixture's main.ts says `// run: check`, else `build`. */
export const runMode = (name: string) =>
  /^\/\/\s*run:\s*check\b/m.test(readFileSync(join(OUTCOMES, name, "src/main.ts"), "utf8")) ? "check" : "build";

/** Native output must not change any directory in the prepared source project. */
export const nativeOutput = (scratch: string, project: string): string =>
  join(scratch, "native", basename(project), "out");

/**
 * The fixture's sources, copied under `scratch/<name>`, with the harness
 * prepended to `main.ts` in build mode, and a tsconfig whose `extends` is
 * **absolute**: a copied relative `extends` resolves to nothing, silently,
 * and the options vanish.
 *
 * The fixture's own `compilerOptions` are kept, `outDir` aside. A defect that
 * needs an option is a different program without it: a stored `null` read
 * under `noUncheckedIndexedAccess` was recorded as agreeing, because this
 * copy wrote its own options and dropped the fixture's.
 */
export function materialise(scratch: string, name: string, sources: string, mode: string, captured?:OracleFilesystem) {
  const dir = join(scratch, name);
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  const read=(file:string)=>captured?captured.readFile(file):readFileSync(file,'utf8');
  if(captured){
    const copy=(source:string,target:string)=>{
      const kind=captured.runtimeKind(source);
      if(kind==='directory'){mkdirSync(target,{recursive:true});for(const entry of captured.runtimeEntries(source))copy(join(source,entry),join(target,entry));}
      else if(kind==='file'){const bytes=captured.readBytes(source);if(bytes===null)throw Error('outcome input disappeared: '+source);writeFileSync(target,bytes);}
      else throw Error('outcome input is not a regular source: '+source);
    };
    copy(sources,join(dir,'src'));
  }else cpSync(sources, join(dir, "src"), { recursive: true });
  const config = join(dirname(sources), "tsconfig.json");
  const configuration=captured?read(config):existsSync(config)?read(config):null;
  const own = configuration===null?{}:JSON.parse(configuration).compilerOptions ?? {};
  const { outDir: _outDir, ...options } = own;
  writeFileSync(
    join(dir, "tsconfig.json"),
    `${JSON.stringify({
      extends: OUTCOME_OPTIONS,
      compilerOptions: { ...options, paths: { [`${RUNTIME_SPECIFIER}*`]: [`${RUNTIME_ROOT}/*`] } },
      include: ["src"],
    }, null, 2)}\n`,
  );
  if (mode === "build") {
    const main = join(dir, "src/main.ts");
    writeFileSync(main, `${read(OUTCOME_HARNESS)}\n${readFileSync(main, "utf8")}`);
  }
  return dir;
}
