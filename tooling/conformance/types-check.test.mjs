import { execFileSync } from "node:child_process";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

test("the types reader covers the schema's TypeKind variants and checks their references", () => {
  const reader = fileURLToPath(new URL("./types-check.mjs", import.meta.url));
  execFileSync(process.execPath, [reader, "--self-test"], { stdio: "inherit" });
});
