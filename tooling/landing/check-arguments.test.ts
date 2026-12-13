import assert from "node:assert/strict";
import { test } from "node:test";
import { foreignArguments, parseCheckArguments, proofMode } from "./check-arguments.ts";

test("a valued option takes its value whatever it looks like, so no value is a mode or a flag", () => {
  const wake = parseCheckArguments(["wake-release", "--pid", "4577", "--what", "--dry-run"]);
  assert.equal(wake.subcommand, "wake-release");
  assert.equal(wake.options.get("--what"), "--dry-run");
  assert.deepEqual([...wake.flags], []);
  assert.equal(proofMode(wake), null);
  assert.equal(proofMode(parseCheckArguments(["wake-release", "--what=--owed-tests"])), null);
  const noted = parseCheckArguments(["abc123", "--note", "--no-wait", "--branch", "--json"]);
  assert.deepEqual([noted.positionals, [...noted.flags]], [["abc123"], []]);
  assert.deepEqual(Object.fromEntries(noted.options), { "--note": "--no-wait", "--branch": "--json" });
});

test("the modes and flags given as such are read as such", () => {
  assert.equal(proofMode(parseCheckArguments(["abc123", "--dry-run"])), "--dry-run");
  assert.equal(proofMode(parseCheckArguments(["--owed-tests", "abc123"])), "--owed-tests");
  assert.equal(proofMode(parseCheckArguments(["--dry-run"])), "--dry-run", "a missing commit is the worker proof's usage error");
  assert.equal(proofMode(parseCheckArguments(["abc123"])), null);
  const rerun = parseCheckArguments(["rerun", "id-1", "--step", "tooling", "--trace-rust-inputs"]);
  assert.deepEqual([rerun.subcommand, rerun.positionals, rerun.options.get("--step"), rerun.flags.has("--trace-rust-inputs")],
    ["rerun", ["rerun", "id-1"], "tooling", true]);
  assert.deepEqual(parseCheckArguments(["abc123", "--branch"]).missing, ["--branch"]);
});

test("a subcommand takes only its own flags and options, so a mode beside it is refused, not dropped", () => {
  const foreign = (...argv: string[]) => foreignArguments(parseCheckArguments(argv));
  assert.deepEqual(foreign("withdraw", "id-1", "--dry-run"), ["--dry-run"]);
  assert.deepEqual(foreign("retry", "id-1", "--owed-tests"), ["--owed-tests"]);
  assert.deepEqual(foreign("status", "--json", "--no-wait", "--branch", "b"), ["--no-wait", "--branch"]);
  assert.deepEqual(foreign("wake-release", "--pid", "4577", "--what", "--dry-run"), [], "a job label that looks like a mode is the label");
  assert.deepEqual(foreign("rerun", "id-1", "--step", "tooling", "--trace-rust-inputs"), []);
  assert.deepEqual(foreign("serve"), []);
  assert.deepEqual(foreign("abc123", "--dry-run", "--branch", "b"), [], "a commit's own flags are the landing's and the proof's");
});
