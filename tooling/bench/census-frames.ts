import assert from "node:assert/strict";

type Backend = "c" | "llvm";
type Slot = {
  declaration: number;
  bytes: string;
  entrySite?: string;
  frameLifetime: boolean;
};

const cRuntimeSlot = /^(?:(?:struct )?NtsTask|struct __nts_block|NTS_FRAME_STRING\(\d+\))\s+(?!\*)/;

function declaration(backend: Backend, line: string): { name: string; bytes: string } | undefined {
  if (backend === "c") {
    const type = cRuntimeSlot.exec(line);
    const local = type
      ? /^(\w+)\s*(?:\[[^\]]+\])?\s*(?:;|=\s*\{.*\};)$/.exec(line.slice(type[0].length))
      : /^[\w *]+\s+(__nts_v\d+_(?:frame|storage|block))\s*(?:\[[^\]]+\])?;$/.exec(line);
    const name = local?.[1];
    return name === undefined ? undefined : { name, bytes: `sizeof ${name}` };
  }
  const alloca = /^(%[\w.$-]+) = alloca (.*)/.exec(line);
  if (!alloca) return undefined;
  const [, name, storage] = alloca;
  if (name === undefined || storage === undefined) return undefined;
  const runtime = /^(%struct\.NtsTask|%nts\.block)(?:,|$)/.exec(storage)?.[1];
  if (runtime) {
    return { name, bytes: `ptrtoint (ptr getelementptr (${runtime}, ptr null, i32 1) to i64)` };
  }
  const frame = name.endsWith(".frame") && /^i8, i64 (\d+),/.exec(storage)?.[1];
  const native = /^%v\d+$/.test(name) && /^\[(\d+) x i8\],/.exec(storage)?.[1];
  const bytes = frame || native;
  return bytes ? { name, bytes } : undefined;
}

function hook(backend: Backend, line: string): RegExpExecArray | null {
  return backend === "c"
    ? /^nts_census_frame\(&(\w+), (\d+), (sizeof \w+), ([01])\);$/.exec(line)
    : /^call void @nts_census_frame\(ptr (%[\w.$-]+), i32 (\d+), i64 (.*), i32 ([01])\)$/.exec(line);
}

/** Audit generated frame storage using the local itself as the identity of each hook. */
export function assertCensusFrameSlots(source: string, backend: Backend): number {
  let count = 0;
  let frame: { label: string; scope: boolean } | undefined;
  const slots = new Map<string, Slot>();
  const blockSlots = new Set<string>();
  const released = new Set<string>();
  for (const [index, raw] of source.split("\n").entries()) {
    if (backend === "llvm" ? raw.startsWith("define ") : /^\w[^\n]*\) \{$/.test(raw)) {
      frame = { label: raw, scope: false };
    }
    const line = raw.trim();
    const location = `${backend}:${index + 1} ${frame?.label ?? "outside a function"}`;
    if (raw === "}" && frame) {
      assert.equal(blockSlots.size + released.size, 0, `${location}: frame hooks bypass a return`);
      assert.ok(slots.size === 0 || frame.scope, `${location}: missing frame scope`);
      for (const [name, slot] of slots) {
        assert.ok(slot.entrySite !== undefined, `${location}: missing entry hook for ${name}`);
      }
      slots.clear();
      frame = undefined;
    }
    if (!frame) continue;

    if (backend === "c" ? line.startsWith("uint64_t __nts_census_scope =") :
      line.startsWith("%census.scope =")) frame.scope = true;
    const local = declaration(backend, line);
    if (backend === "c") {
      assert.doesNotMatch(line, /\((?:struct )?NtsTask\)\s*\{|\bnts_promise_subscribe\(.*\bnts_callback_task\(/,
        `${location}: task needs a named frame slot`);
      assert.ok(local || !cRuntimeSlot.test(line), `${location}: malformed frame declaration`);
    } else if (line.includes(" = alloca ") && /%struct\.NtsTask\b|%nts\.block\b/.test(line)) {
      assert.ok(local, `${location}: malformed frame declaration`);
    }
    if (local) {
      const { name, bytes } = local;
      assert.ok(!slots.has(name), `${location}: duplicate frame slot ${name}`);
      slots.set(name, { declaration: index, bytes, frameLifetime: !frame.scope });
      if (frame.scope) blockSlots.add(name);
      count++;
    }
    if (line.includes("nts_census_frame(")) {
      const parsed = hook(backend, line);
      assert.ok(parsed, `${location}: malformed frame hook`);
      const [, name, site, bytes, entering] = parsed;
      assert.ok(name !== undefined && site !== undefined && bytes !== undefined && entering !== undefined,
        `${location}: incomplete frame hook`);
      const slot = slots.get(name);
      assert.ok(slot, `${location}: hook has no frame slot ${name}`);
      assert.equal(bytes, slot.bytes, `${location}: wrong size for ${name}`);
      if (entering === "1") {
        assert.ok(slot.entrySite === undefined && index === slot.declaration + 1,
          `${location}: duplicate or misplaced entry hook for ${name}`);
        slot.entrySite = site;
      } else {
        assert.equal(site, slot.entrySite, `${location}: different entry and exit sites for ${name}`);
        assert.ok((slot.frameLifetime || blockSlots.has(name)) && !released.has(name),
          `${location}: duplicate or misplaced exit hook for ${name}`);
        released.add(name);
      }
    }
    if (backend === "c" ? /^return(?:\s|;)/.test(line) : line.startsWith("ret ")) {
      const expected = new Set(blockSlots);
      for (const [name, slot] of slots) {
        if (slot.frameLifetime) expected.add(name);
      }
      assert.deepEqual(released, expected, `${location}: unpaired frame slots at return`);
      blockSlots.clear();
      released.clear();
    }
    if (backend === "c" ? /^(?:__nts_b\d+:|goto )|\bgoto __nts_b\d+\b/.test(line) :
      /^[\w.$-]+:/.test(line) || /^(?:br |switch |unreachable$)/.test(line)) {
      assert.equal(blockSlots.size + released.size, 0, `${location}: block frame hooks bypass a return`);
    }
  }
  assert.ok(!frame || slots.size === 0, `${backend}: unclosed function with census frame slots`);
  return count;
}
