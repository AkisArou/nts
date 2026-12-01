// Each route recurses through a different kind of call. `n` decides whether it
// ends: 8 reaches the base case, NaN never does. The bounded runs are the
// controls; the unbounded ones must throw node's RangeError where node does.

function direct(n: number): number {
  if (n < 1) return n;
  return direct(n - 1) + 1;
}

function first(n: number): number {
  if (n < 1) return n;
  return second(n - 1) + 1;
}

function second(n: number): number {
  if (n < 1) return n;
  return first(n - 1) + 1;
}

function throughValue(n: number): number {
  if (n < 1) return n;
  const next = n === 2 ? direct : throughValue;
  return next(n - 1) + 1;
}

function tail(n: number): number {
  if (n < 1) return n;
  return tail(n - 1);
}

function each(n: number, visit: (n: number) => number): number {
  return visit(n);
}

function callback(n: number): number {
  return n < 1 ? n : each(n - 1, callback) + 1;
}

/** Recursion through a getter and through `toString`, which `${}` and `+`
 * call without a call in the source. */
class Chain {
  next: Chain | null = null;
  get depth(): number {
    return this.next === null ? 0 : this.next.depth + 1;
  }
  toString(): string {
    return this.next === null ? "." : `${this.next}.`;
  }
  joined(): string {
    return this.next === null ? "." : "" + this.next + ".";
  }
}

function chain(n: number): Chain {
  const head = new Chain();
  if (n !== n) {
    head.next = head;
    return head;
  }
  let at = head;
  for (let i = 0; i < n; i++) {
    const next = new Chain();
    at.next = next;
    at = next;
  }
  return head;
}

function getter(n: number): number {
  return chain(n).depth;
}

function template(n: number): number {
  return String(chain(n)).length;
}

function concatenation(n: number): number {
  return chain(n).joined().length;
}

function* nested(n: number): Generator<number> {
  if (n < 1) {
    yield n;
    return;
  }
  for (const value of nested(n - 1)) yield value + 1;
}

function generator(n: number): number {
  let total = 0;
  for (const value of nested(n)) total += value;
  return total;
}

/** Recursion through an unnamed callback a builtin calls: no call in the
 * recursive body names a value, and the callback has no name of its own. */
function sorted(n: number): number {
  if (n < 1) return n;
  let depth = 0;
  [2, 1].sort((a, b) => {
    depth = sorted(n - 1) + 1;
    return a - b;
  });
  return depth;
}

function mapped(n: number): number {
  if (n < 1) return n;
  let total = 0;
  for (const value of [n - 1].map((x) => mapped(x))) total = value + 1;
  return total;
}

function visited(n: number): number {
  if (n < 1) return n;
  let total = 0;
  [n - 1].forEach((x) => {
    total = visited(x) + 1;
  });
  return total;
}

function keyed(n: number): number {
  if (n < 1) return n;
  let total = 0;
  new Map([[1, n - 1]]).forEach((value) => {
    total = keyed(value) + 1;
  });
  return total;
}

const routes: ((n: number) => number)[] = [
  direct,
  first,
  throughValue,
  tail,
  callback,
  getter,
  template,
  concatenation,
  generator,
  sorted,
  mapped,
  visited,
  keyed,
];

function attempt(route: number, n: number): string {
  let result = "";
  try {
    try {
      const run = routes[route];
      result = run === undefined ? "no route" : "returned " + run(n);
    } finally {
      result += "|finally";
    }
  } catch (error) {
    if (error instanceof RangeError) {
      result += "|" + error.name + ": " + error.message;
    } else {
      result += "|unexpected error";
    }
  }
  return result + "|continued";
}

export function bounded(): string {
  return routes.map((_, route) => attempt(route, 8)).join("/");
}

export function overflows(): string {
  return routes.map((_, route) => attempt(route, NaN)).join("\n");
}

/** Overflowing again inside the handlers that caught the first overflow. */
let rethrown = 0;
function again(n: number): number {
  try {
    return again(n + 1);
  } catch (error) {
    rethrown++;
    if (rethrown < 3) return again(n + 1);
    throw error;
  }
}

let tidied = false;
function tidy(n: number): number {
  try {
    return tidy(n + 1);
  } finally {
    if (!tidied) {
      tidied = true;
      direct(100000);
    }
  }
}

function caught(run: () => number): string {
  try {
    return "returned " + run();
  } catch (error) {
    return error instanceof RangeError ? error.name + ": " + error.message : "unexpected error";
  }
}

export function overflowsInHandlers(): string {
  const inCatch = caught(() => again(0)) + " " + (rethrown >= 3);
  const inFinally = caught(() => tidy(0)) + " " + tidied;
  return inCatch + "\n" + inFinally;
}

/** An `async` body's overflow rejects its promise; none of it is a throw at
 * its caller. */
async function ascend(n: number): Promise<number> {
  return n < 1 ? n : (await ascend(n - 1)) + 1;
}

export function asynchronous(n: number): void {
  ascend(n).then(
    (value) => console.log("async returned " + value),
    (error) =>
      console.log("async " + (error instanceof RangeError ? error.message : "unexpected error")),
  );
}
