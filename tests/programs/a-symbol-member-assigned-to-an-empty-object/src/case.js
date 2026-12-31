// **JavaScript gives an empty object a member under a well-known symbol.**
//
// `var it = {}; it[Symbol.iterator] = f` declares a member the way `it.next = f`
// does. The checker binds both and typed the object with the second alone, so the
// write was refused: "indexing an object type, which is not an array".
//
//   walked    for…of, an array pattern and a rest over such an object
//   before    the same walks before the write runs, or where it never does
//   named     the control: the same iterator under a string name
//   listed    the member is not a key: `Object.keys`, `for…in`, `JSON.stringify`
//   handed    the object handed on as `any`, before the write and after it

var trace = "";

/** @param {number} n */
function done(n) {
  const said = trace;
  trace = "";
  return said + n;
}

/** @param {number} limit */
function counter(limit) {
  var at = 0;
  return {
    next: function () {
      at = at + 1;
      trace += "n" + at + " ";
      return { value: at, done: at > limit };
    },
    return: function () {
      trace += "r ";
      return {};
    },
  };
}

/** @param {number} n */
export function walked(n) {
  var it = {};
  it[Symbol.iterator] = function () {
    trace += "i ";
    return counter(3);
  };
  var sum = 0;
  for (const x of it) sum += x;
  for (const x of it) {
    sum += x;
    break;
  }
  var [a] = it;
  var [b, ...others] = it;
  trace += sum + " " + a + " " + b + " " + others.length + " ";
  return done(n);
}

/** @param {number} n */
export function before(n) {
  var it = {};
  var walk = function () {
    try {
      for (const x of it) {
        trace += x + " ";
        break;
      }
    } catch (error) {
      trace += error instanceof TypeError ? "TypeError " : "other ";
    }
    try {
      var [a] = it;
      trace += a + " ";
    } catch (error) {
      trace += error instanceof TypeError ? "TypeError " : "other ";
    }
  };
  walk();
  if (n > 0) {
    it[Symbol.iterator] = function () {
      return counter(3);
    };
  }
  walk();
  return done(n);
}

/** @param {number} n */
export function named(n) {
  var it = {};
  it.iterator = function () {
    trace += "i ";
    return counter(3);
  };
  var steps = it.iterator();
  trace += steps.next().value + " ";
  return done(n);
}

/** @param {number} n */
export function listed(n) {
  var it = {};
  it.shown = n;
  it[Symbol.iterator] = function () {
    return counter(3);
  };
  trace += Object.keys(it).length + " " + JSON.stringify(it) + " ";
  for (const key in it) trace += key + " ";
  return done(n);
}

/** @param {any} source */
function first(source) {
  try {
    var [a] = source;
    return a + " ";
  } catch (error) {
    return error instanceof TypeError ? "TypeError " : "other ";
  }
}

/** @param {number} n */
export function handed(n) {
  var it = {};
  var box = { it: it };
  trace += first(it) + first(box.it);
  it[Symbol.iterator] = function () {
    return { next: function () { return { value: 7, done: false }; } };
  };
  trace += first(it) + first(box.it);
  return done(n);
}
