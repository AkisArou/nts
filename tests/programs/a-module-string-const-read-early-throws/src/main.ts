// A string `const` read before its declaration runs throws a ReferenceError,
// though each read is its literal: folding keeps the readiness check. The
// control reads the same text written inline, which nothing guards.
function attempt(run: () => string): string {
  try {
    return run();
  } catch (error) {
    return error instanceof ReferenceError ? "early" : "other";
  }
}

function readLabel(): string { return LABEL + "!"; }
function readInline(): string { return "label" + "!"; }
const before = attempt(readLabel);
const inline = attempt(readInline);
const LABEL = "label";
const after = attempt(readLabel);

export function demo(seed: number): string {
  return `${before} ${inline} ${after} ${readLabel()}${seed}`;
}
