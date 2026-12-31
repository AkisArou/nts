// `import()` of a module that fails after its `await`, of its importers, and of
// one that fails without waiting itself: each promise rejects with the error,
// the same one when it is asked again, and no importer runs. A throw inside a
// function the module calls is the module's own.
//
// The control is `ok.ts`: a chain that waits and succeeds, whose namespace the
// last `import()` answers.

const why = (at: string) => (error: unknown) => {
  console.log("rejected", at, error instanceof Error ? error.name + ": " + error.message : String(error));
};

await import("./bad.ts").catch(why("bad"));
await import("./above-bad.ts").catch(why("above bad"));
await import("./after-slow.ts").catch(why("after slow"));
await import("./calls.ts").catch(why("calls"));
await import("./above-now.ts").catch(why("above now"));
try { await import("./after-slow.ts"); } catch (error) { why("asked again")(error); }

const ok = await import("./ok.ts");
console.log("ok", ok.value, ok.value === (await import("./ok.ts")).value);

export {};
