import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { dataDirectory, projectMembers } from "../gate/reader-inputs/main.ts";
import { projectFor, regularFiles } from "./compile-producer.ts";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
export const CASE_INPUTS=projectMembers(new URL("../../benchmarks/cases/",import.meta.url),"","compiled-program",{member:"case.ts",defaultConfig:"../../tsconfig.fixtures.json",include:"directory"});
const CASES=relative(ROOT,fileURLToPath(dataDirectory(new URL("../../benchmarks/cases/",import.meta.url))));

const hash = (value: string | Uint8Array) => createHash("sha256").update(value).digest("hex");

/** Every benchmark case: a directory under benchmarks/cases with a case.ts. */
export function benchmarkCases(root: string, { allowEmpty = false } = {}): string[] {
  const directory = join(root, CASES);
  if (allowEmpty && !existsSync(directory)) return [];
  const paths = readdirSync(directory, { withFileTypes: true }).filter(entry => entry.isDirectory() && existsSync(join(directory, entry.name, CASE_INPUTS.member)))
    .map(entry => `${CASES}/${entry.name}`).sort();
  assert.ok(allowEmpty || paths.length > 0, "no benchmark cases found; an empty run is not passing"); return paths;
}

/** Canonical options retain array order and remove checkout-specific prefixes. */
function compilerIdentityValue(root: string, value: unknown): unknown {
  if (typeof value === "string" && isAbsolute(value)) {
    const local = relative(root, value);
    return local === "" ? "$root" : !local.startsWith("../") && !isAbsolute(local) ? "$root/" + local.split(sep).join("/") : value;
  }
  if (Array.isArray(value)) return value.map(entry => compilerIdentityValue(root, entry));
  if (value !== null && typeof value === "object") return Object.fromEntries(
    Object.entries(value).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0).map(([key, entry]) => [key, compilerIdentityValue(root, entry)]),
  );
  return value;
}

/** Source identity comes from the SDK's resolved options, roots and sources,
 * plus case-local data. Config syntax only selects those inputs. This is identity validation,
 * not a cache: measured modes still execute every selected cell on every run.
 */
export async function benchmarkIdentities(root: string, paths: string[], scratch: string): Promise<Map<string, string>> {
  const { API } = await import("typescript/sync");
  const api = new API({ cwd: root });
  const identities = new Map<string, string>();
  try {
    for (const path of paths) {
      const config = projectFor(root, path, scratch);
      const snapshot = api.createSnapshot({ openProjects: [config] });
      try {
        const project = snapshot.getConfiguredProject(config);
        assert.ok(project, `benchmark identity cannot resolve project: ${path}`);
        const program = project.program;
        const sources = program.getSourceFileNames();
        const configs = new Set<string>(program.getConfigFileNames());
        const options = { ...program.getCompilerOptions() };
        // This records where options were read, including a generated scratch
        // config. Resolved options and roots carry its compiler-facing meaning.
        delete options.configFilePath;
        assert.ok(sources.includes(join(root, path, "case.ts") as typeof sources[number]), `benchmark identity has no checked entry: ${path}`);
        // The oracle's call population is not a compile input. An actual
        // source import still enters through the checked graph above.
        const data = regularFiles(join(root, path)).filter(file => file !== join(root, path, "case.domains.json") && !configs.has(file));
        const labelOf = (file: string): string => {
          const local = relative(root, file);
          const library = program.getSourceFileMetadata(file)?.isDefaultLibrary;
          const label = library ? `$typescript/lib/${basename(file)}` : !local.startsWith("../") && !isAbsolute(local) ? local : undefined;
          assert.ok(label, `benchmark identity has an undeclared external source: ${file}`);
          return label.split(sep).join("/");
        };
        // A config imported by the program remains a source, even though its
        // role as configuration does not contribute raw bytes.
        const entries: [string, string][] = [...new Set([...sources, ...data])].map(file => [labelOf(file), hash(readFileSync(file))]);
        entries.sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0);
        identities.set(path, hash(JSON.stringify(compilerIdentityValue(root, {
          version: 2, options, roots: project.parsedCommandLine.fileNames.map(labelOf), files: entries,
        }))));
      } finally { snapshot.dispose(); api.clearSourceFileCache(); }
    }
  } finally { api.close(); }
  return identities;
}
