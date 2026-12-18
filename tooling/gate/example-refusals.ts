import {spawn} from "node:child_process";
import {readFileSync} from "node:fs";
import {createInterface} from "node:readline";
import {fileURLToPath} from "node:url";
import {compilerStop} from "../conformance/compile-diagnostics.ts";
import {fileInput} from "./reader-inputs/main.ts";

const table = fileInput(new URL("./example-refusals", import.meta.url));
const token = new URL("./token.sh", import.meta.url);

export type RefusalDiagnostic = {code: string; message: string};
type Observation = {count: number; roots: RefusalDiagnostic[]} | {panic: string} | {unmeasured: string};

export function observeExampleRefusals(project: string, binary: string, cwd?: string): Promise<Observation> {
  return new Promise(resolve => {
    const child = spawn(fileURLToPath(token), ["--case", project, "--backend", "c", "--", binary, "hir", project, "--backend", "c"],
      {cwd, stdio: ["ignore", "pipe", "pipe"]});
    let count = 0, diagnostic = "", spawnError: Error | undefined, panic: string[] | undefined;
    const roots: RefusalDiagnostic[] = [];
    const tally = (line: string) => {
      if (/NTS100[0-9]/.test(line)) count++;
      const refusal = /^  -- .*? (NTS100[0-9]) (.*)$/.exec(line);
      if (refusal) roots.push({code: refusal[1]!, message: refusal[2]!});
    };
    // The raw HIR can be large. Keep the refusal diagnostics and the first line on a stop.
    createInterface({input: child.stdout}).on("line", tally);
    createInterface({input: child.stderr}).on("line", line => {
      tally(line);
      diagnostic ||= line.trim();
      if (!panic && /^thread '[^']*'(?: \(\d+\))? panicked at /.test(line)) panic = [line];
      else if (panic?.length === 1 && line.trim()) panic.push(line);
    });
    child.once("error", error => { spawnError = error; });
    child.once("close", (status, signal) => {
      if (spawnError) resolve({unmeasured: spawnError.message});
      else if (status === 0) resolve({count, roots});
      else if (status === 101 && panic) resolve({panic: compilerStop(panic.join("\n"), status, null)});
      else resolve({unmeasured: [signal ?? `exit ${status}`, diagnostic].filter(Boolean).join(": ")});
    });
  });
}

export function readExampleRefusals(): Map<string, number> {
  const limits = new Map<string, number>();
  for (const line of readFileSync(table, "utf8").split("\n")) {
    const [name, count] = line.trim().split(/\s+/);
    if (!name || name.startsWith("#")) continue;
    if (!count || !/^\d+$/.test(count) || !Number.isSafeInteger(Number(count)) || limits.has(name)) {
      throw Error(`malformed refusal limit for ${name}`);
    }
    limits.set(name, Number(count));
  }
  return limits;
}
