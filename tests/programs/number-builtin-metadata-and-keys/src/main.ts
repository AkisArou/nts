// Node supplies both the content and the order of the initial own keys.
export function prototypeKeys(): string {
  const first = Object.getOwnPropertyNames(Number.prototype);
  first[0] = "changed";
  return first[0] + ":" + Object.getOwnPropertyNames(Number.prototype).join(",");
}

export function constructorKeys(): string {
  return Object.getOwnPropertyNames(Number).join(",")
    + ":" + Object.keys(Number.prototype).length
    + ":" + Object.keys(Number).length;
}

export function ownAndInherited(): string {
  const method = "toExponential";
  return Object.hasOwn(Number.prototype, method) + ":"
    + Object.hasOwn(Number, method) + ":"
    + Object.hasOwn(Number.prototype, "hasOwnProperty");
}

export function functionMetadata(): string {
  const prototype = "prototype";
  const method = "toExponential";
  return Number[prototype][method]["name"] + ":" + Number.prototype[method].length
    + ":" + Number.prototype.toPrecision.name + ":" + Number.prototype.toPrecision.length
    + ":" + Number.prototype.constructor.name + ":" + Number.prototype.constructor.length
    + ":" + Number.parseInt.name + ":" + parseInt.length
    + ":" + Number.parseFloat.name + ":" + parseFloat.length;
}

// The same direct call is also built in isolation by the control.
export function direct(value: number): string {
  return value.toPrecision(2) + ":" + value.toExponential(1);
}

export function shadowed(): string {
  const Number = { prototype: { toExponential: { name: "local", length: 7 } } };
  return Number.prototype.toExponential.name + ":" + Number.prototype.toExponential.length
    + ":" + Object.keys(Number.prototype).join(",");
}
