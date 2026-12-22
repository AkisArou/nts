import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";
import { runtimeBundleSha256 } from "./archive.ts";

test("the bundle digest visits quoted includes once in first-seen order", t => {
  const scratch = mkdtempSync(join(tmpdir(), "nts-runtime-bundle-"));
  t.after(() => rmSync(scratch, { recursive: true, force: true }));
  const generated = join(scratch, "generated");
  mkdirSync(join(generated, "nested"), { recursive: true });

  const root = "#include \"nested/first.h\"\n#include \"second.h\"\n";
  const first = "#if 0\n#  include \"../second.h\"\n#endif\n";
  const second = "/* second fragment */\n";
  writeFileSync(join(generated, "nts_runtime.c"), root);
  writeFileSync(join(generated, "nested/first.h"), first);
  writeFileSync(join(generated, "second.h"), second);

  const files: [string, string][] = [
    ["nts_runtime.c", root],
    [join("nested", "first.h"), first],
    ["second.h", second],
  ];
  const framed = files.map(([name, text]) => `${name}\0${Buffer.byteLength(text)}\0${text}`).join("");
  const expected = createHash("sha256").update(framed).digest("hex");
  assert.equal(runtimeBundleSha256(generated), expected);

  writeFileSync(join(generated, "second.h"), "/* edited fragment */\n");
  assert.notEqual(runtimeBundleSha256(generated), expected);

  rmSync(join(generated, "second.h"));
  assert.throws(() => runtimeBundleSha256(generated), /ENOENT.*second\.h/);

  writeFileSync(join(scratch, "outside.h"), "");
  writeFileSync(join(generated, "nts_runtime.c"), '#include "../outside.h"\n');
  assert.throws(() => runtimeBundleSha256(generated), /escapes the emitted directory.*outside\.h/);
});
