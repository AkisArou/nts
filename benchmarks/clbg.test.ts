// Correctness comes from the Benchmarks Game's published output files, not
// from running one of these ports to manufacture its own expected result.
// Discover installed rows so each program can land in its own pull request.
// Run with: node --test benchmarks/clbg.test.ts
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import test from "node:test";

interface ClbgCase {
  render(n: number): string;
  work(n: number): number;
  seed: number;
}

const casesUrl = new URL("./cases/", import.meta.url);
const cases = readdirSync(casesUrl, { withFileTypes: true })
  .filter((entry) => entry.isDirectory() && entry.name.startsWith("clbg-"))
  .map((entry) => entry.name)
  .sort();
assert.ok(cases.length > 0, "at least one CLBG case must be installed");
assert.ok(cases.includes("clbg-nbody"), "missing CLBG n-body");

function expected(url: URL): string {
  if (url.pathname.endsWith("/clbg-nbody/expected-1000.txt")) {
    // See the adjacent README for the licence and the published output URL.
    const bytes = readFileSync(url);
    assert.equal(createHash("sha256").update(bytes).digest("hex"),
      "76de83d6d51a74f82828547423f516e7815cfe8cfea6290a2831aa173f806de7");
    return bytes.toString("utf8");
  }
  const file = readFileSync(url, "utf8");
  assert.ok(file.startsWith("/*\n"), `${url}: missing licence header`);
  const end = file.indexOf("*/\n");
  assert.ok(end >= 0, `${url}: unterminated licence header`);
  const header = file.slice(0, end);
  assert.match(header, /BSD-3-Clause/);
  assert.match(header, /Copyright/);
  assert.match(header, /https?:\/\//);
  const payload = file.slice(end + 3);
  // PBM is binary. Its published bytes are encoded losslessly to permit a
  // licence notice in expected-200.txt; text fixtures retain every byte.
  if (header.includes("Encoding: base64")) {
    return Buffer.from(payload.replace(/\s/g, ""), "base64").toString("latin1");
  }
  return payload;
}

function checksum(output: string): number {
  let hash = 0;
  for (let i = 0; i < output.length; i++) {
    hash = (hash * 31 + output.charCodeAt(i)) >>> 0;
  }
  return hash;
}

for (const name of cases) {
  const directory = new URL(`${name}/`, casesUrl);
  const fixtures = readdirSync(directory).filter((file) => /^expected-\d+\.txt$/.test(file));
  assert.ok(fixtures.length > 0, `${name}: missing published output`);
  const benchmark: ClbgCase = await import(new URL("case.ts", directory).href);

  for (const fixture of fixtures) {
    const n = Number(fixture.slice("expected-".length, -".txt".length));
    test(`${name}: published output at n=${n}`, () => {
      const oracle = expected(new URL(fixture, directory));
      assert.equal(benchmark.render(n), oracle);
      assert.equal(benchmark.work(n), checksum(oracle));
    });
  }

  test(`${name}: repeated calls reset state and checksum the complete output`, () => {
    assert.ok(Number.isSafeInteger(benchmark.seed) && benchmark.seed > 0);
    const output = benchmark.render(benchmark.seed);
    const value = checksum(output);
    assert.equal(benchmark.work(benchmark.seed), value);
    // A different input between repetitions catches an RNG/table state leak.
    benchmark.work(benchmark.seed + 1);
    assert.equal(benchmark.render(benchmark.seed), output);
    assert.equal(benchmark.work(benchmark.seed), value);
  });

  if (name === "clbg-nbody") {
    test(`${name}: upstream sources and embedded Java classes retain their bytes`, () => {
      for (const [file, hash] of [
        ["nbody.js", "0df64a10d471a8dda39f1c2f38a48d83f4719b5e284275038293fdea919d0e90"],
        ["nbody.cpp", "3a511e1f33313327482457c98e8ab1cb68545481295dbd6501a23ec8e09db5f3"],
        ["nbody.java", "6172dfc2c9b08f2396c176dd12174353a6463437ca53055328d73b8ddaa22084"],
      ]) {
        const source = readFileSync(new URL(`upstream/${file}`, directory));
        assert.equal(createHash("sha256").update(source).digest("hex"), hash, file);
      }

      const source = readFileSync(new URL("upstream/nbody.java", directory));
      const driver = readFileSync(new URL("ref.java", directory));
      const begin = "// Begin vendored NBodySystem and Body from upstream/nbody.java\n";
      const sourceStart = source.indexOf("final class NBodySystem");
      const driverStart = driver.indexOf(begin);
      const driverEnd = driver.indexOf("// End vendored NBodySystem and Body from upstream/nbody.java\n");
      assert.ok(sourceStart >= 0 && driverStart >= 0 && driverEnd > driverStart);
      assert.ok(driver.subarray(driverStart + begin.length, driverEnd).equals(source.subarray(sourceStart)),
        "ref.java: embedded upstream bytes changed");
    });

    test(`${name}: zero steps preserve energy while integration changes it`, () => {
      const [before, after] = benchmark.render(0).split("\n");
      assert.equal(after, before);
      const [initial, final, newline] = benchmark.render(1000).split("\n");
      assert.equal(initial, before);
      assert.notEqual(final, initial);
      assert.equal(newline, "");
    });
  }

  if (name === "clbg-mandelbrot") {
    test(`${name}: partial PBM bytes keep row padding clear`, () => {
      for (const width of [1, 7, 9, 17]) {
        const header = `P4\n${width} ${width}\n`;
        const output = benchmark.render(width);
        const stride = Math.ceil(width / 8);
        assert.ok(output.startsWith(header));
        assert.equal(output.length, header.length + width * stride);
        const paddingMask = (1 << (8 - width % 8)) - 1;
        for (let row = 0; row < width; row++) {
          assert.equal(output.charCodeAt(header.length + (row + 1) * stride - 1) & paddingMask, 0);
        }
      }
    });
  }

  if (name === "clbg-pidigits") {
    test(`${name}: final output lines preserve leading zeroes`, () => {
      // Digits 51–60 in the source program's published pi output.
      assert.ok(benchmark.render(51).endsWith("0         \t:51\n"));
      assert.ok(benchmark.render(60).endsWith("0582097494\t:60\n"));
    });
  }
}
