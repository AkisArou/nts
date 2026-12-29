// The landing check (docs/workflow.md, "Landing: the landing check").
//
//   node tooling/landing/check.ts <commit>             queue it, and wait for its answer
//   node tooling/landing/check.ts <commit> --no-wait   queue it and return
//   node tooling/landing/check.ts <commit> --alone     queue it to land by itself, never beside another change
//   node tooling/landing/check.ts <commit> --after <commit>
//                                                      queue it to land only once the other one has, or
//                                                      behind it in the same landing; it ends if that one does
//   node tooling/landing/check.ts <commit> --dry-run   print its landing steps, tooling tests and estimate; run nothing
//   node tooling/landing/check.ts rerun <id> --step <name>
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
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { main } from "./check-command.ts";

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) process.exitCode = await main(process.argv.slice(2));
