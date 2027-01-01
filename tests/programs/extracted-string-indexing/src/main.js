/** @param {number} index */
export function relativeAt(index) {
  const at = String.prototype.at;
  const value = at.apply("A😀B", [index]);
  return value === undefined ? "missing" : String(value).charCodeAt(0).toString();
}

/** @param {number} index */
export function codeUnit(index) {
  const charCodeAt = String.prototype.charCodeAt;
  return charCodeAt.call(123, index);
}

/** @param {number} index */
export function codePoint(index) {
  const codePointAt = String.prototype.codePointAt.bind("A😀B");
  return codePointAt(index) ?? -1;
}

export function searchDefaults() {
  const first = String.prototype.indexOf;
  const last = String.prototype.lastIndexOf;
  return [
    first.call("undefined!"),
    first.call("anull", null, undefined),
    last.call("ababa", "a"),
    last.call("ababa", "a", undefined),
    last.call("ababa", "a", null),
    last.apply("ababa", ["a", NaN]),
  ].join(",");
}

class Text {
  /** @param {number[]} trace @param {number} step @param {string} text */
  constructor(trace, step, text) {
    this.trace = trace;
    this.step = step;
    this.text = text;
  }

  toString() {
    this.trace.push(this.step);
    return this.text;
  }
}

class Position {
  /** @param {number[]} trace @param {boolean} raises */
  constructor(trace, raises) {
    this.trace = trace;
    this.raises = raises;
  }

  valueOf() {
    this.trace.push(3);
    if (this.raises) throw new RangeError("position");
    return 2;
  }
}

/** @param {number[]} trace @param {boolean} raises */
function search(trace, raises) {
  const indexOf = String.prototype.indexOf;
  return indexOf.call(
    new Text(trace, 1, "abcabc"), new Text(trace, 2, "bc"), new Position(trace, raises),
  );
}

/** @param {boolean} raises */
export function searchOrder(raises) {
  /** @type {number[]} */
  const trace = [];
  try {
    return String(search(trace, raises)) + ":" + trace.join(",");
  } catch (error) {
    return (error instanceof RangeError ? "RangeError:" : "other:") + trace.join(",");
  }
}

export function receiverFailsBeforeNeedle() {
  /** @type {number[]} */
  const trace = [];
  const indexOf = String.prototype.indexOf;
  try {
    indexOf.call(null, new Text(trace, 2, "bc"));
  } catch (error) {
    return error instanceof TypeError && trace.length === 0;
  }
  return false;
}

/** @param {boolean} raises */
export function repeatCount(raises) {
  const repeat = String.prototype.repeat;
  try {
    return repeat.call(12, raises ? -1 : 2);
  } catch (error) {
    return error instanceof RangeError ? "RangeError" : "other";
  }
}

/** @param {boolean} raises */
export function boundCount(raises) {
  /** @type {number[]} */
  const trace = [];
  const repeat = String.prototype.repeat;
  const bound = repeat.bind(12, new Position(trace, raises));
  trace.push(1);
  try {
    return bound() + ":" + trace.join(",");
  } catch (error) {
    return (error instanceof RangeError ? "RangeError:" : "other:") + trace.join(",");
  }
}
