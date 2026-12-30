import { aliased as value, storeAlias } from "./binding.ts";

// Discarding a read of a hoisted var needs neither its value nor a readiness check.
// expect-ir: all: no global.get in readForEffects
// expect-ir: all: no call.extern(nts_refused) in readForEffects
export function readForEffects(): number {
  y;
  void y;
  // @ts-expect-error -- TypeScript diagnoses the intentionally unused operand.
  return (y, 1);
}

function observe(): string {
  return `${typeof y}:${y === undefined}`;
}

const discarded = readForEffects();
const before = observe();
var y = 7;

function readAlias(): string {
  return `${typeof value}:${value === undefined}`;
}

const beforeAlias = readAlias();
storeAlias(7);

function readNumber(): number {
  return y;
}

// Unlike the discarded reads, this read needs a number and runs after the store.
export function results(n: number): string {
  return `${discarded}:${before}:${observe()}:${readNumber() + n}:${beforeAlias}:${readAlias()}`;
}

export function captured(n: number): number {
  const discard = (): void => {
    value;
  };
  discard();
  var value = n;
  return value;
}
