"use strict";

// Node 18b32a3b1552e199a01f1a8d9fd64aa756d3b75b,
// lib/internal/events/abort_listener.js, calls late listeners directly and
// registers pending listeners through EventTarget.
const assert = require("node:assert/strict");
const { addAbortListener } = require("node:events");

async function checkReceiver(alreadyAborted) {
  const controller = new AbortController();
  const signal = controller.signal;
  if (alreadyAborted) controller.abort();

  let observed;
  addAbortListener(signal, function (event) {
    let getter = false;
    try {
      Object.defineProperty(this, "active", {
        get() {
          getter = true;
          return true;
        },
      });
      void this.active;
    } catch (error) {
      assert.equal(error.name, "TypeError");
    }
    observed = [typeof this, this === signal, getter, event?.type, event?.target === signal];
  });
  if (!alreadyAborted) controller.abort();
  await Promise.resolve();

  assert.deepEqual(observed, alreadyAborted
    ? ["undefined", false, false, "abort", true]
    : ["object", true, true, "abort", true]);
}

async function main() {
  await checkReceiver(false);
  await checkReceiver(true);

  let called = false;
  const disposable = addAbortListener(AbortSignal.abort(), () => { called = true; });
  disposable[Symbol.dispose]();
  await Promise.resolve();
  assert.equal(called, false);
}

main().catch((error) => { throw error; });
