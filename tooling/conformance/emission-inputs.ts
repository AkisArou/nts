import { existsSync, mkdirSync, readdirSync, readFileSync, statSync } from "node:fs";
import { basename, dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { benchmarkCases } from "../bench/case-inputs.ts";
import { projectFor } from "../bench/compile-producer.ts";
import { launchMarkerOf } from "../bench/launch-marker.ts";
import { materialise as suiteCase, workspace } from "../census/project.ts";
import { selectTypescript } from "../census/suites/typescript.ts";
import { dataDirectory } from "../gate/reader-inputs/main.ts";
import { materialise, outcomeFixtures, runMode } from "./outcomes-project.ts";

export const CORPORA = ["benchmarks", "programs", "outcomes", "typescript", "runtime"] as const;
export type Corpus = typeof CORPORA[number];
export type Subject = { name: string; corpus: Corpus; files: string[]; spread: string; size: number };
export type Project = { config: string; mode: "check" | "whole" | "axis"; source?: string; workload?: string };

const rootPath = fileURLToPath(new URL("../..", import.meta.url));
const programs = relative(rootPath, fileURLToPath(dataDirectory(new URL("../../tests/programs/", import.meta.url))));
const suite = relative(rootPath, fileURLToPath(dataDirectory(new URL("../../tests/typescript/", import.meta.url))));
const runtime = dataDirectory(new URL("../../runtime/", import.meta.url));

export function filesUnder(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true })
    .filter(entry => !["node_modules", ".git", "dist", "build", "target"].includes(entry.name))
    .flatMap(entry => {
      const file = join(directory, entry.name);
      return entry.isDirectory() ? filesUnder(file) : statSync(file, { throwIfNoEntry: false })?.isFile() ? [file] : [];
    }).sort();
}

function directories(root: string, dir: string): string[] {
  return readdirSync(join(root, dir), { withFileTypes: true })
    .filter(entry => entry.isDirectory())
    .map(entry => join(dir, entry.name)).sort();
}

export function population(root: string, corpora: readonly Corpus[]): Subject[] {
  return corpora.flatMap(corpus => {
    const paths = {
      benchmarks: () => benchmarkCases(root),
      programs: () => directories(root, programs).filter(dir => filesUnder(join(root, dir)).some(file => /(?:\.ts|tsconfig\.json)$/.test(file))),
      outcomes: () => outcomeFixtures().map(name => join("tests/outcomes", name)),
      typescript: () => selectTypescript(join(root, suite), "").map(({ path }) => join(suite, path)),
      runtime: () => [
        ...directories(root, "runtime/node"),
        ...directories(root, "runtime").filter(dir => dir !== "runtime/node"),
      ].filter(dir => existsSync(join(root, dir, "tsconfig.json"))),
    }[corpus]();
    return paths.map(name => {
      const files = corpus === "typescript" ? [join(root, name)] : filesUnder(join(root, name));
      return { name, corpus, files, spread: corpus === "typescript" ? dirname(name) : corpus,
        size: files.reduce((total, file) => total + statSync(file).size, 0) };
    });
  });
}

/** Start with inexpensive representatives, then visit the remaining cases.
 * A second, larger case from a suite folder exercises more of its feature
 * within a small input budget. Keep it with the first so that a folder's
 * more representative case also runs early. */
export function prioritized(subjects: readonly Subject[]): Subject[] {
  const strata = Map.groupBy(subjects, subject => subject.spread);
  const small = (a: Subject, b: Subject) => a.size - b.size || a.name.localeCompare(b.name);
  const folders = [...strata.values()].map(rows => rows.toSorted(small));
  const representatives = (ordered: Subject[]) => {
    if (ordered[0]!.corpus !== "typescript") return ordered.slice(0, 2);
    const largestSmall = ordered.findLast(row => row.size <= 8 * 1024);
    return largestSmall && largestSmall !== ordered[0] ? [ordered[0]!, largestSmall] : ordered.slice(0, 1);
  };
  folders.sort((a, b) => small(a[0]!, b[0]!));
  const firstInEachCorpus = [...Map.groupBy(folders.map(rows => rows[0]!), row => row.corpus).values()]
    .map(rows => rows[0]!);
  const first = new Set(firstInEachCorpus);
  const spread = [...firstInEachCorpus, ...folders.flatMap(representatives).filter(row => !first.has(row))];
  const selected = new Set(spread);
  return [...spread, ...subjects.filter(row => !selected.has(row)).sort(small)];
}

export function prepareProject(root: string, subject: Subject, scratch: string): Project {
  mkdirSync(scratch, { recursive: true });
  const dir = join(root, subject.name), own = join(dir, "tsconfig.json");
  switch (subject.corpus) {
    case "typescript": {
      workspace(scratch, "ts");
      suiteCase(scratch, readFileSync(dir, "utf8"), dir, "ts");
      return { config: join(scratch, "tsconfig.json"), mode: "whole", source: dir };
    }
    case "outcomes": {
      const mode = runMode(basename(dir));
      const project = materialise(scratch, "outcome", join(dir, "src"), mode);
      return { config: join(project, "tsconfig.json"), mode: mode === "check" ? "check" : "whole",
        source: join(project, "src/main.ts") };
    }
    case "benchmarks": {
      const source = join(dir, "case.ts");
      const launch = launchMarkerOf(root, relative(root, source));
      const config = projectFor(root, subject.name, scratch);
      return launch ? { config, mode: "whole", source } : { config, mode: "check", workload: source };
    }
    case "programs":
      return { config: projectFor(root, subject.name, scratch), mode: "check" };
    case "runtime":
      return { config: own, mode: "axis" };
  }
}

export const sharedInputs = [
  new URL("../../tsconfig.fixtures.json", import.meta.url),
  new URL("../../package.json", import.meta.url),
  dataDirectory(new URL("../../benchmarks/common/", import.meta.url)),
  runtime,
  new URL("./outcomes-oracle.ts", import.meta.url),
  new URL("./outcomes-harness.ts", import.meta.url),
  new URL("./outcomes-node-preload.ts", import.meta.url),
  new URL("../census/project.ts", import.meta.url),
];
