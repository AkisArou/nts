// Module globals by who reads them. A global nothing reads needs no storage,
// and its store goes -- but the value it would have stored is still
// evaluated, so a call that computes it still runs.
//
// `sink` is written and never read: the store goes and `count` still runs,
// which `calls` shows. `published` is exported and nothing here reads it: an
// export is a reader. `counter` is read only through a namespace import.

import * as values from "./values";

let calls = 0;

function count(n: number): number {
  calls++;
  return n * 2;
}

let sink = 0;

export let published = 0;

export function onlyWritten(n: number): number {
  sink = count(n);
  return calls;
}

export function exportedAndUnreadHere(n: number): number {
  published = n + 1;
  return n;
}

export function readThroughANamespace(n: number): number {
  values.bump(n);
  return values.counter;
}
