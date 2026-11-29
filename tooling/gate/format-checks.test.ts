import assert from "node:assert/strict";
import {mkdirSync, writeFileSync} from "node:fs";
import {join} from "node:path";
import {test, type TestContext} from "node:test";
import {failureIdentityFrame, framedFailureIdentity} from "./failure-identity.ts";
import {gitArguments} from "./git-arguments/main.ts";
import {copyModuleClosure} from "./module-closure-fixture.ts";
import {fixtureInput} from "./reader-inputs/main.ts";
import {readStepInstrument} from "./step-result.ts";
import {fixtureEnvironment} from "./test-environment.ts";
import {testScratch} from "./test-scratch.ts";
import {spawnTest} from "./test-wait.ts";

const entry = fixtureInput(new URL("./format-checks.ts", import.meta.url), {dataNamespaces: {}});

function fixture(t: TestContext) {
  const root = testScratch(t, "format-check"), bin = join(root, "bin");
  const instrument = join(root, "instrument.json"), attempt = "format-control";
  const env = fixtureEnvironment(t, {
    CARGO_HOME: join(root, "cargo-home"), RUSTUP_HOME: join(root, "rustup-home"),
    NTS_GATE_STEP_RESULT: instrument, NTS_GATE_STEP_ATTEMPT: attempt,
  });
  copyModuleClosure([entry], root);
  mkdirSync(bin);
  const run = (command: string, args: string[], step?: string) => spawnTest(command, args, {
    cwd: root, encoding: "utf8", env: {...env, PATH: `${bin}:${env.PATH}`, NTS_GATE_STEP: step},
  });
  return {
    write(file: string, body: string) { writeFileSync(join(root, file), body); },
    tool(name: string, script: string) { writeFileSync(join(bin, name), script, {mode: 0o755}); },
    git(args: string[]) {
      const result = run("git", gitArguments(args));
      assert.equal(result.status, 0, result.stderr);
    },
    check(step: string, args: string[] = []) {
      const result = run(process.execPath, [join(root, "tooling/gate/format-checks.ts"), step, ...args], step);
      return {...result, rows: framedFailureIdentity(step, result.stdout), instrument: readStepInstrument(instrument, step, attempt)};
    },
  };
}

test("C formatting reports every changed file after clang-format completes", t => {
  const f = fixture(t), files = ["b.c", "a file.c"];
  f.tool("clang-format", "#!/bin/sh\nprintf 'int x;\\n'\n");
  for (const file of files) f.write(file, "int x ;\n");
  const bad = f.check("format", files);
  assert.equal(bad.status, 1, bad.stderr);
  assert.deepEqual(bad.rows, ['["path","a file.c"]', '["path","b.c"]']);
  f.write("a file.c", "int x;\n");
  assert.deepEqual(f.check("format", files).rows, ['["path","b.c"]']);
  f.write("b.c", "int x;\n");
  assert.equal(f.check("format", files).status, 0);
  f.tool("clang-format", '#!/bin/sh\ncase "$2" in *.c) [ "$2" = "b.c" ] ;; esac\n');
  const incomplete = f.check("format", files);
  assert.equal(incomplete.status, 1);
  assert.equal(incomplete.rows, undefined, "a tool error invalidates earlier comparisons");
});

test("rustfmt identifies absolute paths relative to the tree, collapsing repeated files", t => {
  const f = fixture(t);
  f.tool("rustup", "#!/bin/sh\nprintf 'no overrides\\n'\n");
  f.tool("cargo", "#!/bin/sh\n[ \"$*\" = 'fmt --check -- --files-with-diff' ] || exit 2\nprintf '%s/a.rs\\n%s/b.rs\\n%s/a.rs\\n' \"$PWD\" \"$PWD\" \"$PWD\"\nexit 1\n");
  const bad = f.check("rustfmt");
  assert.equal(bad.status, 1, bad.stderr);
  assert.deepEqual(bad.rows, ['["path","a.rs"]', '["path","b.rs"]']);
  f.tool("cargo", "#!/bin/sh\nprintf '%s/a.rs\\n' \"$PWD\"\nprintf 'error: could not parse b.rs\\n' >&2\nexit 1\n");
  const incomplete = f.check("rustfmt");
  assert.equal(incomplete.status, 1);
  assert.match(incomplete.stderr, /could not parse b.rs/);
  assert.equal(incomplete.rows, undefined);
  f.tool("cargo", "#!/bin/sh\nprintf '%s/a.rs\\n' \"$PWD\"\nexit 0\n");
  const inconsistent = f.check("rustfmt");
  assert.equal(inconsistent.status, 1, "cargo can return zero after rustfmt stops mid-report");
  assert.match(inconsistent.stderr, /Cargo exited 0 while reporting files/);
  assert.equal(inconsistent.rows, undefined);
  f.tool("cargo", "#!/bin/sh\nexit 0\n");
  assert.equal(f.check("rustfmt").status, 0);
});

test("rustfmt reports Cargo termination as an instrument failure without path identities", t => {
  const f = fixture(t);
  f.tool("rustup", "#!/bin/sh\nprintf 'no overrides\\n'\n");
  f.tool("cargo", "#!/bin/sh\nprintf '%s/a.rs\\n' \"$PWD\"\nkill -TERM $$\n");
  const result = f.check("rustfmt");
  assert.equal(result.status, 1, result.stderr);
  assert.equal(result.instrument?.kind, "tooling-setup");
  assert.equal(result.instrument.verdict, "INSTRUMENT");
  assert.match(result.instrument.reason, /Cargo command: killed by SIGTERM/);
  assert.equal(result.rows, undefined);
});

test("reformat identifies whitespace-only edits from Git, keeping complete filenames", t => {
  const f = fixture(t);
  const files = ["space name.ts", "line\nbreak.rs", "semantic.mjs"];
  f.git(["init", "-q"]);
  for (const file of files) f.write(file, "const name = 1;\n");
  f.git(["add", "--", ...files]);
  f.git(["-c", "user.email=fixture@example.com", "-c", "user.name=Fixture", "commit", "-qm", "baseline"]);
  assert.equal(f.check("reformat").status, 0);
  f.write(files[0]!, "const name=1;\n");
  f.write(files[1]!, "const name =1;\n");
  f.write(files[2]!, "const name = 2;\n");
  const result = f.check("reformat");
  assert.equal(result.status, 1, result.stderr);
  assert.deepEqual(result.rows, ['["path","line\\nbreak.rs"]', '["path","space name.ts"]']);
});

test("a report must be complete, nonempty, and unique in the correct step log", () => {
  const read = (log: string) => framedFailureIdentity("format", log);
  const frame = failureIdentityFrame("format", [["path", "é.c"], ["path", "a.c"], ["path", "é.c"]]);
  assert.deepEqual(read("ordinary diagnostics\n" + frame + "extra output"), ['["path","a.c"]', '["path","é.c"]']);
  for (const log of [
    "", frame + frame, frame.slice(0, -1), frame.slice(0, -3) + "\n", frame + frame.slice(0, -3),
    frame.replace('"version":1', '"version":2'), frame.replace('"count":3', '"count":2'),
    frame.replace('["path","a.c"]', "[]"), frame.replace('["path","a.c"]', '["path",1]'),
    failureIdentityFrame("reformat", [["path", "a.c"]]), failureIdentityFrame("format", []),
  ]) assert.equal(read(log), undefined, log);
});
