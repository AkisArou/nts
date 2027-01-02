// A getter that answers nothing types its setter's parameter `undefined`, and
// so does an immediately called function's parameter with no argument. The
// first function drops what it stores; the others read it back.

class Unread {
  get x() { return; }
  set x(_) { }
}

/** @param {number} n */
export function unread(n) {
  new Unread().x = n;
  return n;
}

class Read {
  last = "";
  get x() { return; }
  set x(v) { this.last = typeof v + (v === undefined) + (v == null); }
}

/** @param {number} n */
export function readByTheSetter(n) {
  const read = new Read();
  read.x = n;
  const number = read.last;
  read.x = String(n);
  const string = read.last;
  read.x = undefined;
  return number + "," + string + "," + read.last;
}

/** @param {number} n */
export function readByAnotherName(n) {
  let held;
  const target = {
    get y() { throw new Error("not read"); },
    set y(v) { held = v; },
  };
  ({ a: target.y } = { a: n });
  return held === n && held !== undefined;
}

/** @param {number} n */
export function parameterWithoutAnArgument(n) {
  let answer = "";
  (function (given, absent) {
    if (n > 0) absent = given;
    answer = typeof absent + (absent === undefined) + (absent ? "set" : "unset");
  })(n);
  return answer;
}

/** @param {number} n */
export function parameterInAClosure(n) {
  let answer = "";
  (function (absent) {
    const missing = () => absent === undefined;
    const before = missing();
    absent = n;
    answer = String(before) + missing() + typeof absent;
  })();
  return answer;
}

class Defaulted {
  sum = 0;
  get x() { return; }
  set x(v) { this.sum += (v ?? 5) * 10 + (v || 6); }
}

/** @param {number} n */
export function presentOrTheDefault(n) {
  const defaulted = new Defaulted();
  defaulted.x = n;
  defaulted.x = undefined;
  let total = 0;
  (function (kept) {
    for (let i = 0; i < 3; i++) kept ??= n + i;
    total = kept;
  })();
  return defaulted.sum * 100 + total;
}

/** @param {number} n */
export function addedTo(n) {
  let answer = "";
  (function (absent) {
    absent = n;
    absent += 3;
    answer = String(absent);
    absent = "s";
    absent += n;
    answer += absent;
  })();
  return answer;
}

// The control: the same parameter, which nothing but `undefined` reaches.
/** @param {number} n */
export function onlyUndefined(n) {
  let answer = "";
  (function (given, absent) {
    if (n > 0) absent = undefined;
    answer = typeof absent + (absent === undefined) + given;
  })(n);
  return answer;
}

/** @param {number} n */
export function booleansUnderBitwise(n) {
  let mask = 7;
  mask &= n > 1;
  return ((n !== 0) & (n !== 1)) * 100 + ((n > 2) | 8) * 10 + mask + ~(n > 0);
}
