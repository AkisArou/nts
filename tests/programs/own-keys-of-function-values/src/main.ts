class WithMethod {
  method(): number {
    return 1;
  }
}

class Constructor {}

export function strictOwnKeys(): boolean {
  const ordinary = function () {};
  return !ordinary.hasOwnProperty("caller") &&
    !ordinary.hasOwnProperty("arguments") &&
    ordinary.hasOwnProperty("prototype") &&
    "caller" in ordinary && "arguments" in ordinary;
}

export function kindOwnKeys(): boolean {
  const arrow = () => 1;
  const method = new WithMethod().method;
  const generator = function* () { yield 1; };
  return arrow.hasOwnProperty("length") &&
    !Object.hasOwn(arrow, "prototype") &&
    !Object.hasOwn(method, "prototype") &&
    Object.prototype.hasOwnProperty.call(generator, "prototype") &&
    Object.hasOwn(Constructor, "prototype") &&
    "prototype" in Constructor;
}

function keyAt(index: number): string {
  const keys = ["length", "name", "prototype", "caller", "arguments", "call", "unlisted"];
  return keys[Math.abs(index) % keys.length] ?? "missing";
}

export function computedKeys(index: number): string {
  const key = keyAt(index);
  const ordinary = function () {};
  const arrow = () => {};
  const method = new WithMethod().method;
  const generator = function* () { yield 1; };
  return `${ordinary.hasOwnProperty(key)} ${Object.hasOwn(arrow, key)} ` +
    `${Object.prototype.hasOwnProperty.call(method, key)} ${Object.hasOwn(generator, key)} ` +
    `${Object.hasOwn(Constructor, key)} ${key in ordinary}`;
}

export function control(index: number): string {
  const key = keyAt(index);
  const object = { length: 1, name: "control", prototype: 0 };
  return `${object.hasOwnProperty(key)} ${Object.hasOwn(object, key)} ` +
    `${Object.prototype.hasOwnProperty.call(object, key)} ${key in object}`;
}
