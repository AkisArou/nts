import assert from "node:assert/strict";

type Backend = "c" | "llvm";
type Slot = {
  declaration: number;
  bytes: string;
  entrySite?: string;
  frameLifetime: boolean;
};
/** An LLVM `alloca` with no entry hook, which must be a promotable variable. */
type Register = { name: string; type: string; location: string; inEntry: boolean };

const cRuntimeSlot = /^(?:(?:struct )?NtsTask|struct __nts_block|NTS_FRAME_STRING\(\d+\))\s+(?!\*)/;

function cDeclaration(line: string): { name: string; bytes: string } | undefined {
  const type = cRuntimeSlot.exec(line);
  const local = type
    ? /^(\w+)\s*(?:\[[^\]]+\])?\s*(?:;|=\s*\{.*\};)$/.exec(line.slice(type[0].length))
    : /^[\w *]+\s+(__nts_v\d+_(?:frame|storage|block))\s*(?:\[[^\]]+\])?;$/.exec(line);
  const name = local?.[1];
  return name === undefined ? undefined : { name, bytes: `sizeof ${name}` };
}

/**
 * Every LLVM `alloca`: its name, the type it allocates as spelled, and the
 * byte count its census hook must carry, tied to that spelling structurally:
 * the literal N of `[N x i8]` or of the counted form `i8, i64 N`, and
 * otherwise LLVM's own size of the spelled type.
 */
function llvmAlloca(line: string): { name: string; type: string; bytes: string } | undefined {
  const alloca = /^(%[\w.$-]+) = alloca (.*)$/.exec(line);
  if (!alloca) return undefined;
  const [, name, storage] = alloca;
  assert.ok(name !== undefined && storage !== undefined);
  const type = storage.replace(/, align \d+$/, "");
  const literal = /^\[(\d+) x i8\]$/.exec(type)?.[1] ?? /^i8, i64 (\d+)$/.exec(type)?.[1];
  return {
    name,
    type,
    bytes: literal ?? `ptrtoint (ptr getelementptr (${type}, ptr null, i32 1) to i64)`,
  };
}

function hook(backend: Backend, line: string): RegExpExecArray | null {
  return backend === "c"
    ? /^nts_census_frame\(&(\w+), (\d+), (sizeof \w+), ([01])\);$/.exec(line)
    : /^call void @nts_census_frame\(ptr (%[\w.$-]+), i32 (\d+), i64 (.*), i32 ([01])\)$/.exec(line);
}

const escape = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

// Keep the Objective-C ownership handoff immediately before the return.
const llvmReturnHandoff = /^%[\w.$-]+ = call ptr @objc_autoreleaseReturnValue\(ptr %[\w.$-]+\)$/;

/**
 * An unhooked entry-block `alloca` is accepted only as a variable the
 * optimizer promotes: every other use is a whole load or store of its own
 * type at its own address.
 * Any other use lets its address escape, which makes it storage the frame-slot
 * owner did not issue.
 */
function assertRegister(register: Register, body: readonly string[]) {
  const { name, type, location, inEntry } = register;
  assert.ok(inEntry, `${location}: unowned alloca ${name}: outside the entry block`);
  const mention = new RegExp(`${escape(name)}(?![\\w.$-])`);
  const align = "(?:, align \\d+)?";
  const load = new RegExp(`^%[\\w.$-]+ = load ${escape(type)}, ptr ${escape(name)}${align}$`);
  const store = new RegExp(`^store ${escape(type)} (\\S+), ptr ${escape(name)}${align}$`);
  for (const line of body) {
    if (!mention.test(line) || line.startsWith(`${name} = alloca `)) continue;
    const stored = store.exec(line)?.[1];
    assert.ok(load.test(line) || (stored !== undefined && !mention.test(stored)),
      `${location}: unowned alloca ${name}: \`${line}\` is neither a load nor a store of ${type}`);
  }
}

/**
 * Audit generated frame storage using the local itself as the identity of each
 * hook. On LLVM every `alloca` is one the frame-slot owner issued: followed by
 * its entering hook, or a register (`assertRegister`).
 */
export function assertCensusFrameSlots(source: string, backend: Backend): number {
  let count = 0;
  let frame: { label: string; scope: boolean; entered: boolean; body: string[] } | undefined;
  const slots = new Map<string, Slot>();
  const blockSlots = new Set<string>();
  const released = new Set<string>();
  const registers: Register[] = [];
  let unhooked: Register | undefined;
  for (const [index, raw] of source.split("\n").entries()) {
    if (backend === "llvm" ? raw.startsWith("define ") : /^\w[^\n]*\) \{$/.test(raw)) {
      frame = { label: raw, scope: false, entered: false, body: [] };
    }
    const line = raw.trim();
    const location = `${backend}:${index + 1} ${frame?.label ?? "outside a function"}`;
    if (unhooked && !line.startsWith(`call void @nts_census_frame(ptr ${unhooked.name},`)) {
      // No entering hook: no slot, and accepted only as a register.
      slots.delete(unhooked.name);
      blockSlots.delete(unhooked.name);
      registers.push(unhooked);
      count--;
    }
    unhooked = undefined;
    if (raw === "}" && frame) {
      assert.equal(blockSlots.size + released.size, 0, `${location}: frame hooks bypass a return`);
      assert.ok(backend === "llvm" || slots.size === 0 || frame.scope, `${location}: missing frame scope`);
      for (const [name, slot] of slots) {
        assert.ok(slot.entrySite !== undefined, `${location}: missing entry hook for ${name}`);
      }
      for (const register of registers) assertRegister(register, frame.body);
      registers.length = 0;
      slots.clear();
      frame = undefined;
    }
    if (!frame) continue;
    frame.body.push(line);

    if (backend === "c" ? line.startsWith("uint64_t __nts_census_scope =") :
      line.startsWith("%census.scope =")) frame.scope = true;
    let local: { name: string; bytes: string; type?: string } | undefined;
    if (backend === "c") {
      local = cDeclaration(line);
      assert.doesNotMatch(line, /\((?:struct )?NtsTask\)\s*\{|\bnts_promise_subscribe\(.*\bnts_callback_task\(/,
        `${location}: task needs a named frame slot`);
      assert.ok(local || !cRuntimeSlot.test(line), `${location}: malformed frame declaration`);
    } else {
      local = llvmAlloca(line);
      assert.ok(local || !/\balloca\b/.test(line.replace(/@[\w.$-]+|%[\w.$-]+|"[^"]*"/g, "")),
        `${location}: malformed alloca`);
    }
    if (local) {
      const { name, bytes } = local;
      assert.ok(!slots.has(name) && !registers.some(register => register.name === name),
        `${location}: duplicate frame slot ${name}`);
      // A slot outside the entry block (LLVM) or after the census scope lives
      // for its block, and leaves before the block's return.
      const block = frame.scope || (backend === "llvm" && frame.entered);
      slots.set(name, { declaration: index, bytes, frameLifetime: !block });
      if (block) blockSlots.add(name);
      if (local.type !== undefined) unhooked = { name, type: local.type, location, inEntry: !frame.entered };
      count++;
    }
    const frameHook = line.includes("nts_census_frame(");
    if (frameHook) {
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
    // A slot's address can reach a later instruction through a derived
    // pointer. Require a return epilogue once the first slot is released.
    if (backend === "llvm" && released.size && line && !line.startsWith(";") && !frameHook) {
      assert.ok(line === "call i64 @nts_census_site(i64 %census.scope)" || llvmReturnHandoff.test(line),
        `${location}: frame exit hook precedes \`${line}\``);
    }
    if (backend === "llvm" && /^(?:br |switch |ret |ret$|unreachable$)/.test(line)) frame.entered = true;
  }
  assert.ok(!frame || slots.size === 0, `${backend}: unclosed function with census frame slots`);
  return count;
}
