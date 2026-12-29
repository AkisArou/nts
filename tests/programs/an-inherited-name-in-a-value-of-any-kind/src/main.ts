// `"valueOf" in value` where `value` is TypeScript's `{}`.
//
// Every object inherits `Object.prototype`, so `"valueOf" in {}` is true, and
// `in` on a primitive is a `TypeError`. A receiver typed `{}` may be either,
// so it is held erased, and the shortcut that answers an object type's
// inherited names could not take it: the expression folded to `false` for an
// object and a primitive alike. Found by test262's
// language/expressions/in/S8.12.6_A2_T1.js.
//
// An erased receiver asking for a name `Object.prototype` has now asks its
// tag: an object, an array or a function answers true, and any other value,
// `null` and `undefined` among them, throws a `TypeError`.
//
// **The controls** are receivers of a declared object type, which the
// shortcut already answered: one with a name it declares, and one whose
// optional own field has an inherited name, present or not.

function inherits(value: {}): string {
  try {
    return `${"valueOf" in value} ${"toString" in value}`;
  } catch (e) {
    return e instanceof TypeError ? "TypeError" : "other";
  }
}

// `null` and `undefined` are not `{}`: an `any` receiver holds them.
function inheritsAny(value: any): string {
  try {
    return `${"valueOf" in value}`;
  } catch (e) {
    return e instanceof TypeError ? "TypeError" : "other";
  }
}

function pick(n: number): {} {
  switch (n & 7) {
    case 0:
      return {};
    case 1:
      return "a";
    case 2:
      return n;
    case 3:
      return () => n;
    case 4:
      return [n];
    case 5:
      return true;
    default:
      return { n };
  }
}

function absent(n: number): any {
  return (n & 1) === 0 ? null : undefined;
}

interface Named {
  a: number;
  toString?: () => string;
}

function named(n: number): Named {
  if ((n & 1) === 0) {
    return { a: n };
  }
  return { a: n, toString: () => "own" };
}

const declared: { a: number } = { a: 1 };
const control = `${"valueOf" in declared} ${"a" in declared}`;

export function observed(n: number): string {
  const own = named(n);
  return `${inherits(pick(n))},${"toString" in own} ${"valueOf" in own},${control}`;
}

export function anAbsentReceiver(n: number): string {
  return inheritsAny(absent(n));
}
