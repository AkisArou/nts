import * as config from "./config.ts";
import { config as forwarded } from "./facade.ts";
import * as live from "./live.ts";

const enum Inline {
  Off = 0,
}

enum Regular {
  Off = 0,
}

// The dead RegExp arms deliberately require a construct lowering refuses.
// A fold after lowering would be too late to make these functions compile.
export function constEnum(n: number): number {
  return !Inline.Off ? n + 1 : /dead/.test("dead") ? 1 : 0;
}

export function regularEnum(n: number): number {
  return !Regular.Off ? n + 2 : /dead/.test("dead") ? 1 : 0;
}

export function importedConst(n: number): number {
  return config.disabled ? /dead/.test("dead") ? 1 : 0 : n + 3;
}

export function importedLet(n: number): number {
  live.setDisabled(false);
  if (live.disabled) return 2;
  live.setDisabled(n > 0);
  return live.disabled ? 1 : 0;
}

export function reexportedConst(n: number): number {
  return forwarded.disabled ? /dead/.test("dead") ? 1 : 0 : n + 4;
}
