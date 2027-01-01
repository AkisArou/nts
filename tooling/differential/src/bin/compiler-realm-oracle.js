// Enumerate the initial objects in the pinned Node realm. The requested roots
// are the whole selection. No property list or descriptor comes from nts.
const names = process.argv.slice(1);
const rows = new Map();
const pending = [];
const seen = new WeakMap([
  [Object.prototype, "Object.prototype"],
  [Function.prototype, "Function.prototype"],
]);

function idOf(object, path) {
  if (object === null) return null;
  if (!seen.has(object)) {
    seen.set(object, path);
    pending.push(object);
  }
  return seen.get(object);
}

function numberBits(value) {
  const view = new DataView(new ArrayBuffer(8));
  view.setFloat64(0, value);
  return view.getBigUint64(0).toString(16).padStart(16, "0");
}

function valueOf(value, path) {
  switch (typeof value) {
    case "number": return {number: numberBits(value)};
    case "string": return {string: value};
    case "boolean": return {boolean: value};
    case "object":
    case "function": return {intrinsic: idOf(value, path)};
    default: throw new Error(`unrecognised realm property ${path}`);
  }
}

function propertyOf(object, key) {
  const desc = Object.getOwnPropertyDescriptor(object, key);
  const symbol = typeof key === "symbol";
  const name = symbol ? key.description.replace(/^Symbol\./, "") : key;
  if (symbol && Symbol[name] !== key) throw new Error(`unexpected symbol ${name}`);
  const path = `${seen.get(object)}.${name}`;
  return {
    key: symbol ? {well_known_symbol: name[0].toUpperCase() + name.slice(1)} : {string: key},
    configurable: desc.configurable,
    enumerable: desc.enumerable,
    ...(Object.hasOwn(desc, "value")
      ? {kind: "data", value: valueOf(desc.value, path), writable: desc.writable}
      : {kind: "accessor",
         get: desc.get ? idOf(desc.get, `get ${path}`) : null,
         set: desc.set ? idOf(desc.set, `set ${path}`) : null}),
  };
}

function isConstructor(object) {
  try {
    Reflect.construct(function () {}, [], object);
    return true;
  } catch (error) {
    if (!(error instanceof TypeError)) throw error;
    return false;
  }
}

function slotsOf(object) {
  if (Array.isArray(object)) return "array";
  try {
    return {string: String.prototype.valueOf.call(object)};
  } catch (error) {
    if (!(error instanceof TypeError)) throw error;
  }
  try {
    return {number: numberBits(Number.prototype.valueOf.call(object))};
  } catch (error) {
    if (!(error instanceof TypeError)) throw error;
    return "ordinary";
  }
}

// Register all root names before visiting properties. Number.parseInt and
// Number.parseFloat must reach the already registered global identity.
for (const name of names) {
  const value = name.split(".").reduce((object, key) => object[key], globalThis);
  idOf(value, name);
}
for (const object of pending) {
  const id = seen.get(object);
  rows.set(id, {
    id,
    parent: idOf(Object.getPrototypeOf(object), `${id}[[Prototype]]`),
    slots: slotsOf(object),
    function: typeof object === "function" ? {constructible: isConstructor(object)} : null,
    properties: Reflect.ownKeys(object).map(key => propertyOf(object, key)),
  });
}
console.log(JSON.stringify(Object.fromEntries(rows)));
