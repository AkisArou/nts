import { execFileSync, spawnSync } from "node:child_process";
import { constants, copyFileSync, cpSync, lstatSync, mkdirSync, readlinkSync, realpathSync, symlinkSync } from "node:fs";
import { dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { gitArguments } from "../gate/git-arguments/main.ts";

/** Link read inputs at their repository-relative paths in a fresh workspace. */
export function fixtureWorkspace(root: string, workspace: string, shared: readonly string[]): void {
  mkdirSync(workspace);
  linkFixtureInputs(root, workspace, shared);
}

export function linkFixtureInputs(root: string, workspace: string, shared: readonly string[]): void {
  for (const path of shared) {
    const destination = join(workspace, path);
    mkdirSync(dirname(destination), { recursive: true });
    symlinkSync(join(root, path), destination);
  }
}

/** Include local edits and new source files, excluding ignored build output. */
export function fixtureFiles(root: string, directory: string): string[] | null {
  const top = spawnSync("git", gitArguments(["rev-parse", "--show-toplevel"]), { cwd: directory, encoding: "utf8" });
  if (top.error) throw top.error;
  if (top.status !== 0 || realpathSync(top.stdout.trim()) !== realpathSync(root)) return null;
  const listed = execFileSync("git", gitArguments(["ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", "."]),
    { cwd: directory, encoding: "utf8", maxBuffer: 64 << 20 });
  // A deleted working-tree path may still be in the index. lstat retains dangling fixture links.
  return [...new Set(listed.split("\0").filter(Boolean))]
    .filter(file => lstatSync(join(directory, file), { throwIfNoEntry: false }) !== undefined).sort();
}

/** Copy writable fixture files at their original depth, preserving relative links. */
export function copyFixtureDirectory(root: string, workspace: string, path: string, { allowUnversioned = false } = {}): string {
  const source = join(root, path);
  const destination = join(workspace, path);
  if (!lstatSync(source).isDirectory() || lstatSync(destination, { throwIfNoEntry: false }))
    throw new Error(`fixture ${source} cannot be mirrored at ${destination}`);
  const files = fixtureFiles(root, source);
  if (files === null) {
    if (!allowUnversioned) throw new Error(`fixture ${source} is outside its Git checkout`);
    cpSync(source, destination, { recursive: true, verbatimSymlinks: true });
    return destination;
  }
  mkdirSync(destination, { recursive: true });
  const physicalSource = realpathSync(source);
  for (const file of files) {
    const input = join(source, file);
    const output = join(destination, file);
    const stat = lstatSync(input);
    if (realpathSync(dirname(input)) !== join(physicalSource, dirname(file)))
      throw new Error(`fixture input ${input} has a symbolic link ancestor`);
    mkdirSync(dirname(output), { recursive: true });
    if (stat.isSymbolicLink()) {
      const link = readlinkSync(input);
      const target = relative(source, resolve(dirname(input), link));
      if (isAbsolute(link) || target === ".." || target.startsWith(`..${sep}`))
        throw new Error(`fixture link ${input} escapes its copied directory: ${link}`);
      symlinkSync(link, output);
    }
    else if (stat.isFile()) copyFileSync(input, output, constants.COPYFILE_FICLONE | constants.COPYFILE_EXCL);
    else throw new Error(`fixture input ${input} is neither a file nor a symbolic link`);
  }
  return destination;
}
