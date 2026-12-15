import assert from "node:assert/strict";
import { test } from "node:test";
import { slicePlacementProblems } from "./slice-placers.ts";

test("a slice placement outside the reviewed placers is refused; a reviewed placer, a test and a look-alike flag are not", () => {
  const placements = [
    "spawn('systemd-run', ['--user', '--scope', `--slice=${slice}`, '--', 'true']);\n",
    "run(['systemd-run', '--slice', slice, 'true']);\n",
    "start(['Slice', 's', slice]);\n",
    "const unit = `Slice=${slice}`;\n",
    "const args = rankedScopeArgs(rank, env);\n",
    "const args = scopeArgs(cpus, placement, owner);\n",
    "const group = startBoundSlice(slice, owner);\n",
    "const args = toolingSliceArgs(env, rank);\n",
  ];
  for (const source of placements)
    assert.match(slicePlacementProblems("tooling/gate/new-launcher.ts", source).join("\n"), /places work in a named slice; .*requirePlacement/, source);
  assert.deepEqual(slicePlacementProblems("tooling/gate/admit.ts", placements[0]!), []);
  assert.deepEqual(slicePlacementProblems("tooling/gate/new-launcher.test.ts", placements[0]!), []);
  assert.deepEqual(slicePlacementProblems("tooling/census/run262.ts", "const slice1 = argv.includes('--slice1');\n"), []);
});
