// run: build
// provider: rc
// sanitizer: address
//
// The source of tests/programs/an-owner-outlives-what-is-borrowed-from-it
// under the address sanitizer: what outlives its owner reads freed memory here.

// A reference read out of an object is good only while the object is, so the
// object has to stay alive on **every path the borrow is read on**, not only on
// the ones that go on naming it.
//
// Each function reads `item` out of a box, lets go of the box on some path --
// returns it, throws it, stores it, captures it, hands it on -- and reads
// `item` after that on another path, or on the same one.
//
// Two rules were wrong. A box the function returned anywhere was not held to
// its other exits, and a parameter the function had taken over counted as the
// caller's: `this.box = box; this.box = null` freed it with `item` still to be
// read.

class Item {
  value: number;
  extra: number;
  constructor(value: number) {
    this.value = value;
    this.extra = value + 1;
  }
}

class Box {
  item: Item;
  constructor(value: number) {
    this.item = new Item(value);
  }
}

class Shelf {
  box: Box | null = null;
  boxes: Box[] = [];

  keep(box: Box, n: number): number {
    const item = box.item;
    this.box = box;
    this.box = null;
    let total = 0;
    for (let i = 0; i < n; i++) {
      total += twice(i) + item.value;
    }
    return total + item.extra;
  }

  // The control: the box stays the caller's, so nothing here counts.
  look(box: Box, n: number): number {
    const item = box.item;
    let total = 0;
    for (let i = 0; i < n; i++) {
      total += twice(i) + item.value;
    }
    return total + item.extra;
  }
}

// A small whole number out of any argument, so that every case runs.
function few(n: number): number {
  return n >= 1 && n <= 9 ? Math.floor(n) : 3;
}

function twice(value: number): number {
  return value * 2;
}

function pick(n: number, out: number[]): Box | null {
  const box = new Box(n);
  const item = box.item;
  if (n > 5) {
    return box;
  }
  const more = twice(n);
  out[0] = more > 3 ? item.value + more : item.extra;
  return null;
}

function pickInALoop(n: number, out: number[]): Box | null {
  const box = new Box(n);
  const item = box.item;
  let total = 0;
  for (let i = 0; i < n + 2; i++) {
    if (i > 5) {
      return box;
    }
    total += item.value + twice(i);
  }
  out[0] = total + item.extra;
  return null;
}

function pickInATry(n: number, out: number[]): Box | null {
  const box = new Box(n);
  const item = box.item;
  try {
    if (n > 5) {
      return box;
    }
    out[0] = twice(n);
  } finally {
    out[0] += item.value;
  }
  out[0] += item.extra;
  return null;
}

class Full extends Error {
  box: Box;
  constructor(box: Box) {
    super("full");
    this.box = box;
  }
}

function throwOnOnePath(n: number): number {
  const box = new Box(n);
  const item = box.item;
  if (n > 5) {
    throw new Full(box);
  }
  const more = twice(n);
  return more > 3 ? item.value + more : item.extra;
}

function storeOnOnePath(shelf: Shelf, n: number): number {
  const box = new Box(n);
  const item = box.item;
  if (n > 1) {
    shelf.box = box;
    shelf.box = null;
  }
  const more = twice(n);
  return more > 3 ? item.value + more : item.extra;
}

function call(read: (() => number) | null): number {
  return read === null ? 0 : read();
}

function captureOnOnePath(n: number): number {
  const box = new Box(n);
  const item = box.item;
  let read: (() => number) | null = null;
  if (n > 1) {
    read = () => box.item.value;
  }
  const first = call(read);
  read = null;
  const more = twice(n);
  return first + (more > 3 ? item.value + more : item.extra);
}

function handOnOnOnePath(shelf: Shelf, n: number): number {
  const box = new Box(n);
  const item = box.item;
  let total = 0;
  if (n > 1) {
    total = shelf.keep(box, n);
  }
  const more = twice(n);
  return total + (more > 3 ? item.value + more : item.extra);
}

function replaceTheParameter(box: Box, n: number): number {
  const item = box.item;
  box = new Box(n + 100);
  let total = box.item.value;
  for (let i = 0; i < n; i++) {
    total += twice(i) + item.value;
  }
  return total + item.extra;
}

function pushAndEmpty(boxes: Box[], box: Box, n: number): number {
  const item = box.item;
  boxes.push(box);
  boxes.pop();
  let total = 0;
  for (let i = 0; i < n; i++) {
    total += twice(i) + item.value;
  }
  return total + item.extra;
}

function pushAndTruncate(shelf: Shelf, box: Box, n: number): number {
  const item = box.item;
  shelf.boxes.push(box);
  shelf.boxes.length = 0;
  let total = 0;
  for (let i = 0; i < n; i++) {
    total += twice(i) + item.value;
  }
  return total + item.extra;
}

export function returnedOnOnePath(n: number): number {
  n = few(n);
  const out = [0];
  const box = pick(n, out);
  return out[0] + (box === null ? 0 : box.item.value);
}

export function returnedFromALoop(n: number): number {
  n = few(n);
  const out = [0];
  const box = pickInALoop(n, out);
  return out[0] + (box === null ? 0 : box.item.value);
}

export function returnedThroughAFinally(n: number): number {
  n = few(n);
  const out = [0];
  const box = pickInATry(n, out);
  return out[0] + (box === null ? 0 : box.item.value);
}

export function thrownOnOnePath(n: number): number {
  n = few(n);
  try {
    return throwOnOnePath(n);
  } catch (error) {
    return error instanceof Full ? -error.box.item.value : 0;
  }
}

export function storedOnOnePath(n: number): number {
  n = few(n);
  return storeOnOnePath(new Shelf(), n);
}

export function capturedOnOnePath(n: number): number {
  n = few(n);
  return captureOnOnePath(n);
}

export function handedOnOnOnePath(n: number): number {
  n = few(n);
  return handOnOnOnePath(new Shelf(), n);
}

export function keptThenDropped(n: number): number {
  n = few(n);
  const shelf = new Shelf();
  let total = 0;
  for (let i = 0; i < n + 1; i++) {
    total += shelf.keep(new Box(n + i), n);
  }
  return total;
}

export function lookedAt(n: number): number {
  n = few(n);
  const shelf = new Shelf();
  let total = 0;
  for (let i = 0; i < n + 1; i++) {
    total += shelf.look(new Box(n + i), n);
  }
  return total;
}

export function parameterReplaced(n: number): number {
  n = few(n);
  let total = 0;
  for (let i = 0; i < n + 1; i++) {
    total += replaceTheParameter(new Box(n + i), n);
  }
  return total;
}

export function pushedThenPopped(n: number): number {
  n = few(n);
  const boxes: Box[] = [];
  let total = 0;
  for (let i = 0; i < n + 1; i++) {
    total += pushAndEmpty(boxes, new Box(n + i), n);
  }
  return total;
}

export function pushedThenTruncated(n: number): number {
  n = few(n);
  const shelf = new Shelf();
  let total = 0;
  for (let i = 0; i < n + 1; i++) {
    total += pushAndTruncate(shelf, new Box(n + i), n);
  }
  return total;
}

for (const n of [1, 2, 7]) {
  observe("returnedOnOnePath " + n, String(returnedOnOnePath(n)));
  observe("returnedFromALoop " + n, String(returnedFromALoop(n)));
  observe("returnedThroughAFinally " + n, String(returnedThroughAFinally(n)));
  observe("thrownOnOnePath " + n, String(thrownOnOnePath(n)));
  observe("storedOnOnePath " + n, String(storedOnOnePath(n)));
  observe("capturedOnOnePath " + n, String(capturedOnOnePath(n)));
  observe("handedOnOnOnePath " + n, String(handedOnOnOnePath(n)));
  observe("keptThenDropped " + n, String(keptThenDropped(n)));
  observe("lookedAt " + n, String(lookedAt(n)));
  observe("parameterReplaced " + n, String(parameterReplaced(n)));
  observe("pushedThenPopped " + n, String(pushedThenPopped(n)));
  observe("pushedThenTruncated " + n, String(pushedThenTruncated(n)));
}
done();
