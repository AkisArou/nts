/** @param {number} index */
export function arrayBorrowed(index) {
  const source = [10, 20, 30];
  const method = source.at;
  const target = [4, 5, 6];
  return String(method.call(target, index));
}

/** @param {number} index */
export function arrayDirect(index) {
  const target = [4, 5, 6];
  return String(target.at(index));
}

export function arrayMetadata() {
  const at = Array.prototype.at;
  const map = Array.prototype["map"];
  return typeof at + ":" + at.name + ":" + at.length + ":" + map.name + ":" + map.length;
}

export function arrayIdentity() {
  const xs = [1, 2];
  return xs.at === Array.prototype.at
    && xs.map === Array.prototype.map
    && Array.prototype[Symbol.iterator] === Array.prototype.values;
}

export function bareArrayMethodThrows() {
  const method = [1, 2].at;
  try {
    method(0);
  } catch (error) {
    return error instanceof TypeError;
  }
  return false;
}

export function arrayMethodCannotConstruct() {
  const method = Array.prototype.map;
  try {
    new method();
  } catch (error) {
    return error instanceof TypeError;
  }
  return false;
}

/** @param {number} index */
export function stringBorrowed(index) {
  const source = "not the receiver";
  const method = source.charAt;
  return method.call("A😀B", index);
}

/** @param {number} index */
export function stringDirect(index) {
  return "A😀B".charAt(index);
}

export function stringConversions() {
  const charAt = String.prototype.charAt;
  const slice = String.prototype.slice;
  return charAt.call(123, 1) + ":" + slice.call("abc", -2, undefined);
}

class Index {
  /**
   * @param {number[]} trace
   * @param {number} position
   * @param {boolean} raises
   */
  constructor(trace, position, raises) {
    this.trace = trace;
    this.position = position;
    this.raises = raises;
  }

  valueOf() {
    this.trace.push(this.position);
    if (this.raises) throw new RangeError("index conversion");
    return this.position;
  }
}

export function arrayObjectIndex() {
  /** @type {number[]} */
  const trace = [];
  const at = Array.prototype.at;
  const value = at.call([4, 5, 6], new Index(trace, 1, false));
  return String(value) + ":" + trace.join(",");
}

export function arrayObjectIndexDirect() {
  /** @type {number[]} */
  const trace = [];
  const value = [4, 5, 6].at(new Index(trace, 1, false));
  return String(value) + ":" + trace.join(",");
}

/** @param {boolean} raises */
export function stringIndexHooks(raises) {
  /** @type {number[]} */
  const trace = [];
  const slice = String.prototype.slice;
  try {
    const text = slice.call("abcd", new Index(trace, 1, raises), new Index(trace, 3, false));
    return text + ":" + trace.join(",");
  } catch (error) {
    return String(error instanceof RangeError) + ":" + trace.join(",");
  }
}

/** @param {boolean} raises */
export function stringIndexHooksDirect(raises) {
  /** @type {number[]} */
  const trace = [];
  try {
    const text = "abcd".slice(new Index(trace, 1, raises), new Index(trace, 3, false));
    return text + ":" + trace.join(",");
  } catch (error) {
    return String(error instanceof RangeError) + ":" + trace.join(",");
  }
}

export function boxedStringIdentity() {
  const valueOf = String.prototype.valueOf;
  return valueOf.call(Object("boxed"));
}

export function stringIdentityAndMetadata() {
  const trim = String.prototype.trimLeft;
  return trim === String.prototype.trimStart && trim === " ".trimStart
    && trim.name === "trimStart" && trim.length === 0;
}

export function stringMethodCannotConstruct() {
  const method = String.prototype.charAt;
  try {
    new method();
  } catch (error) {
    return error instanceof TypeError;
  }
  return false;
}

export function bareStringMethodThrows() {
  const method = "receiver".charAt;
  try {
    method(0);
  } catch (error) {
    return error instanceof TypeError;
  }
  return false;
}
