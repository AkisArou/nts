import {execFileSync, spawnSync} from "node:child_process";
import {readFileSync, statSync} from "node:fs";
import {isAbsolute, relative, sep} from "node:path";
import {runAsCommand} from "../differential/command-entry/main.ts";
import {cargoSync} from "./cargo.ts";
import {failureIdentityFrame} from "./failure-identity.ts";
import {gitArguments} from "./git-arguments/main.ts";
import {ToolingInstrumentError} from "./step-result.ts";

function report(step: string, paths: readonly string[], heading: string, advice: string): number {
  if (!paths.length) return 0;
  const files = [...new Set(paths)].sort();
  for (const line of [`  ${heading}`, ...files.map(path => `    ${/[\r\n]/.test(path) ? JSON.stringify(path) : path}`), `  ${advice}`]) {
    process.stdout.write(line + "\n");
  }
  process.stdout.write(failureIdentityFrame(step, files.map(path => ["path", path])));
  return 1;
}

function clangFormat(files: readonly string[]): number {
  const bad: string[] = [];
  for (const file of files) {
    const result = spawnSync("clang-format", ["--style=file", file], {maxBuffer: 16 * 1024 * 1024});
    if (result.error) throw result.error;
    process.stderr.write(result.stderr);
    if (result.status !== 0) return 1;
    if (!result.stdout.equals(readFileSync(file))) bad.push(file);
  }
  return report("format", bad, "not formatted:", "run: clang-format --style=file -i runtime/c/*.c runtime/c/*.h runtime/c/tests/*.c");
}

function rustFormat(): number {
  // rustfmt.toml sets the format. A function pushed past Clippy's line limit
  // by formatting carries #[expect(clippy::too_many_lines)].
  const result = cargoSync(["fmt", "--check", "--", "--files-with-diff"], {encoding: "utf8", maxBuffer: 16 * 1024 * 1024});
  if (result.error || result.signal) {
    throw new ToolingInstrumentError("tooling-setup", "Cargo command: " + (result.error?.message ?? "killed by " + result.signal));
  }
  if (result.status === 0) {
    if (!result.stdout) return 0;
    process.stderr.write("Cargo exited 0 while reporting files. The result cannot be trusted.\n");
  }
  const reported = result.stdout.split("\n"), complete = reported.pop() === "";
  const paths = reported.map(path => relative(process.cwd(), path));
  if (result.status === 1 && !result.stderr.trim() && complete && paths.length && reported.every(isAbsolute) &&
      paths.every(path => path && path !== ".." && !path.startsWith(".." + sep) && !isAbsolute(path))) {
    return report("rustfmt", paths, "not formatted:", "run: cargo fmt");
  }
  process.stdout.write(result.stdout);
  process.stderr.write(result.stderr);
  return 1;
}

function gitOutput(args: readonly string[]): Buffer {
  return execFileSync("git", gitArguments(args), {maxBuffer: 16 * 1024 * 1024});
}

function gitPaths(args: readonly string[]): string[] {
  const paths = new TextDecoder("utf-8", {fatal: true}).decode(gitOutput(args)).split("\0");
  if (paths.pop() !== "") throw Error("incomplete Git path list");
  return paths;
}

function reformatted(): number {
  // Strip whitespace to catch reflows that can bury real diffs. This smoke
  // check covers whitespace-only edits. Removing syntax changes the bytes.
  const sources = ["--", "*.rs", "*.ts", "*.mjs"];
  const changed = gitPaths(["diff", "--no-ext-diff", "--name-only", "-z", ...sources])
    .filter(file => statSync(file, {throwIfNoEntry: false})?.isFile());
  if (!changed.length) return 0;
  const committed = new Set(gitPaths(["ls-tree", "-r", "--name-only", "-z", "HEAD"]));
  const withoutWhitespace = (bytes: Buffer) => bytes.toString("latin1").replace(/[ \t\n\v\f\r]/g, "");
  const bad = changed.filter(file => {
    const before = committed.has(file) ? withoutWhitespace(gitOutput(["show", `HEAD:${file}`])) : "";
    return before === withoutWhitespace(readFileSync(file));
  });
  return report("reformat", bad, "changed with no content, only formatting:",
    "commit it deliberately or revert it -- a reformat nobody claims buries three sessions' real diffs");
}

runAsCommand(import.meta.url, () => {
  const [step, ...files] = process.argv.slice(2);
  switch (step) {
    case "format": return clangFormat(files);
    case "rustfmt": return rustFormat();
    case "reformat": return reformatted();
    default: throw Error("expected format, rustfmt or reformat");
  }
});
