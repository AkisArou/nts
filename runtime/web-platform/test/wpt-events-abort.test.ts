// Node 24.20's exact WPT directory revisions, using the canonical source classes.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { createHostNodeWebPlatform } from "../host/node-runtime.ts";
import { AbortController, AbortSignal, CustomEvent, DOMException, Event, EventTarget } from "../src/index.ts";
import { abortSignalSubscribe } from "../src/core/abort.ts";
import { runWptFixtures } from "./wpt/runner.ts";
import type { WptManifest } from "./wpt/runner.ts";

const root = new URL("./wpt/", import.meta.url);
const manifest = JSON.parse(readFileSync(new URL("events-abort/manifest.json", root), "utf8")) as WptManifest;

test("internal abort algorithms receive no receiver on either subscription path", () => {
  for (const alreadyAborted of [false, true]) {
    const controller = new AbortController();
    if (alreadyAborted) controller.abort();

    let called = false;
    let receiver: unknown;
    controller.signal[abortSignalSubscribe](function (this: unknown) {
      called = true;
      receiver = this;
    });
    if (!alreadyAborted) controller.abort();

    assert.equal(called, true);
    assert.equal(receiver, undefined);
  }
});

test("WPT events and abort — Node 24.20 directory revisions", async (suite) => {
  await runWptFixtures(suite, root, manifest, (reportError) => {
    const runtime = createHostNodeWebPlatform({}, {}, reportError);
    return {
      globals: { AbortController, AbortSignal, CustomEvent, DOMException, Event, EventTarget },
      close: () => runtime.close(),
    };
  });
});
