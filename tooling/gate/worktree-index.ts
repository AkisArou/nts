import { spawnSync } from "node:child_process";
import { runAsCommand } from "../differential/command-entry/main.ts";
import { gitArguments } from "./git-arguments/main.ts";

/** Rebuild a prepared checkout's index even if its cached tree claims it already matches. */
export function rebuildIndexArguments(commit: string): string[] {
  return ["read-tree", "--reset", "-u", commit];
}

runAsCommand(import.meta.url, () => {
  const [tree, commit] = process.argv.slice(2);
  if (!tree || !commit) throw Error("usage: worktree-index.ts <tree> <commit>");
  // Give Git the pinned shell's lock on fd 3 so it can finish under that
  // lock even if the helper and shell exit while Git is updating the tree.
  const result = spawnSync("git", gitArguments(rebuildIndexArguments(commit)),
    { cwd: tree, stdio: ["inherit", "inherit", "inherit", 9] });
  if (result.error) throw result.error;
  return result.status ?? 1;
});
