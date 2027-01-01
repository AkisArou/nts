import {oracleToolchainLocation} from '../../gate/host-environment.ts';
// The TypeScript conformance suite's selection: every case under
// `tests/typescript/<under>`, as the records `nts-test262-protocol select`
// writes for test262, so the runner treats both suites alike.
//
// A case is a strict TypeScript file with test262's front matter. Its
// `features:` name the concepts it exercises; they are the suite's index from
// concept to case, and the report's by-feature section. A TypeScript case has
// no negatives (a program that must not compile is `tests/refusals`'s), no
// includes and no flags beyond `module` and `async`.

import { createHash } from "node:crypto";
import { mkdirSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";

import { bodyOf, featuresOf, flagsOf, harnessFor, harnessHashOf } from "../project.ts";
import {REPOSITORY,oracleIdentity} from "../../differential/oracle-services.ts";
import {fileInput} from '../../gate/reader-inputs/main.ts';

const ORACLE_FILE = "oracle.ts";
const sourceHash = (file: URL) => createHash("sha256").update(readFileSync(file)).digest("hex");
const identityInputs={
  oracle:fileInput(new URL('./typescript-oracle.ts',import.meta.url)),
  preparation:fileInput(new URL('../attempt262-worker.ts',import.meta.url)),
  workspace:fileInput(new URL('../project.ts',import.meta.url)),
  fixtureOptions:fileInput(new URL('../../../tsconfig.fixtures.json',import.meta.url)),
};
const referenceInputs=[
  ['../typescript-oracles.ts',fileInput(new URL('../typescript-oracles.ts',import.meta.url))],
  ['../typescript-oracle-results.ts',fileInput(new URL('../typescript-oracle-results.ts',import.meta.url))],
  ['../../differential/kept-answers.ts',fileInput(new URL('../../differential/kept-answers.ts',import.meta.url))],
  ['../typescript-oracle-capture.ts',fileInput(new URL('../typescript-oracle-capture.ts',import.meta.url))],
] as const;

export const TYPESCRIPT_FIXTURE_OPTIONS = identityInputs.fixtureOptions;
const suiteInput = new URL(import.meta.url);

/** The source files used in typescriptOracleIdentity, for record replay. */
export const TYPESCRIPT_ORACLE_INPUTS = [suiteInput, ...Object.values(identityInputs), ...referenceInputs.map(([, input]) => input)];

/** A raw checkpoint measures this source oracle, not only the nts binary. */
export function typescriptOracleIdentity(observed = {
  oracle: () => oracleIdentity(oracleToolchainLocation()),
  hash: sourceHash,
}) {
  return {
    oracle: observed.oracle(),
    materializer: {
      roots: [ORACLE_FILE],
      producer: "pinned transpileModule",
      harness: harnessHashOf("ts"),
      suiteSha256: observed.hash(suiteInput),
      oracleSha256: observed.hash(identityInputs.oracle),
      preparationSha256: observed.hash(identityInputs.preparation),
      referenceSources: referenceInputs.map(([path,input])=>[path,observed.hash(input)]),
      workspaceSha256: observed.hash(identityInputs.workspace),
      fixtureOptionsSha256: observed.hash(TYPESCRIPT_FIXTURE_OPTIONS),
    },
  };
}

/** The record one case is selected as, in the protocol's shape. */
export type Selected = {
  path: string;
  schedule: "planned";
  variant_id: string;
  strict_prefix: string;
  includes: string[];
  features: string[];
  flags: string[];
  source_hash: string;
  body_hash: string;
  function_token: false;
};

const hash = (text: string) => createHash("sha256").update(text).digest("hex").slice(0, 16);

/** Every `.ts` case under `root/under`, sorted by path. */
export function selectTypescript(root: string, under: string): Selected[] {
  const files: string[] = [];
  const walk = (dir: string) => {
    for (const entry of readdirSync(dir).sort()) {
      const path = join(dir, entry);
      if (statSync(path).isDirectory()) walk(path);
      else if (entry.endsWith(".ts")) files.push(path);
    }
  };
  walk(join(root, under));
  return files.map((file) => {
    const source = readFileSync(file, "utf8");
    const path = relative(root, file);
    return {
      path,
      schedule: "planned",
      variant_id: `${path}#strict`,
      strict_prefix: "",
      includes: [],
      features: featuresOf(source),
      flags: flagsOf(source),
      source_hash: hash(source),
      body_hash: hash(bodyOf(source)),
      function_token: false,
    };
  });
}

function typeScriptOracleBody(source: string): string { return `${harnessFor(source)}\n${bodyOf(source)}\nexport {};\n`; }

/** The selected suite is authored as .ts; its harness supplies ESM scope. */
export function materialiseTypeScriptOracle(source: string, scratch: string): string {
  const file = join(scratch, "oracle.ts");
  writeFileSync(join(scratch, "package.json"), JSON.stringify({type: "module"}) + "\n");
  writeFileSync(file, typeScriptOracleBody(source));
  return file;
}

/** Create the original inputs before the first capture consults their parent
 * listings. Executable snapshots live elsewhere and can be released at once. */
export function materialiseTypeScriptOracleProject(source:string,directory:string):string{
  mkdirSync(directory,{recursive:true});
  const file=materialiseTypeScriptOracle(source,directory);
  writeFileSync(join(directory,'oracle.js'),'');
  writeFileSync(join(directory,'tsconfig.json'),JSON.stringify({extends:join(REPOSITORY,'tsconfig.fixtures.json'),files:[file],include:[]})+'\n');
  return file;
}

