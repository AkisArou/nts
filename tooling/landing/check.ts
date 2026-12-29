// The landing check (docs/workflow.md, "Landing: the landing check").
//
//   node tooling/landing/check.ts <commit>             queue it, and wait for its answer
//   node tooling/landing/check.ts <commit> --no-wait   queue it and return
//   node tooling/landing/check.ts <commit> --alone     queue it to land by itself, never beside another change
//   node tooling/landing/check.ts <commit> --dry-run   its landing steps, deferred steps and estimate,
//                                                      and its owed tree checks on the landing candidate
//                                                      (0 they ran green, 1 one is red, 3 not run or held)
//   node tooling/landing/check.ts <commit> --owed-tests  its landing's tooling tests on the landing candidate
//   node tooling/landing/check.ts rerun <id> --step <name> [--trace-rust-inputs]
//                                                      one step of a refused landing, again, in this tree
//   node tooling/landing/check.ts status [--json]      the service, the queue, recent answers, the pool
//   node tooling/landing/check.ts withdraw <id|commit> it never lands
//   node tooling/landing/check.ts retry <id>           check a held change again, first
//   node tooling/landing/check.ts serve                drain the queue (the service's unit runs this)
//   node tooling/landing/check.ts wake-release --pid <pid> --what <job>
//                                                      start the service to release a protection no
//                                                      landing holds (the machine line runs this)
//
// A queued change is rebased onto the newest main, with the changes waiting
// beside it stacked on one another, checked with the landing steps their
// paths owe, and, green, lands: main fast-forwards and is pushed,
// the task's branch is deleted here and on GitHub, and its pool tree is reset
// to the new main. `--branch <name>` names the task's branch when the tree's
// checked-out branch is not it. Exit status: 0 landed, 1 refused or
// withdrawn, 3 held, 2 a usage or environment error.
import { execFileSync } from "node:child_process";
import { dirname, join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { gitArguments } from "../gate/git-arguments/main.ts";
import { parseCheckArguments, proofMode } from "./check-arguments.ts";

function proofRepository() {
  const git = (cwd: string, args: string[]) =>
    execFileSync("git", gitArguments(args), { cwd, encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] }).trim();
  const common = git(process.cwd(), ["rev-parse", "--path-format=absolute", "--git-common-dir"]);
  const root = dirname(common);
  const main = git(root, ["rev-parse", "--verify", "refs/heads/main^{commit}"]);
  const module = "tooling/landing/worker-proof.ts";
  const worker = git(root, ["ls-tree", "--name-only", main, "--", module]) ? pathToFileURL(join(root, module)).href : null;
  return { root, common, main, worker };
}

async function workerProof(args: string[], mode: "--dry-run" | "--owed-tests"): Promise<void> {
  try {
    const repository = proofRepository();
    // The local module bootstraps the introducing change against a main that
    // predates worker proofs. A committed accepted entry owns the whole proof.
    const { startWorkerProof } = repository.worker
      ? await import(repository.worker) as typeof import("./worker-proof.ts")
      : await import("./worker-proof.ts");
    await startWorkerProof(import.meta.url, args, repository);
  } catch (error) {
    const label = mode === "--owed-tests" ? "owed tooling tests" : "tree checks";
    console.log(`landing: ${label} NOT RUN: could not load main's worker proof: ${(error as Error).message}`);
    process.exitCode = 3;
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  const args = process.argv.slice(2), mode = proofMode(parseCheckArguments(args));
  if (mode !== null) {
    await workerProof(args, mode);
  } else {
    const { main } = await import("./check-command.ts");
    process.exitCode = await main(args);
  }
}
