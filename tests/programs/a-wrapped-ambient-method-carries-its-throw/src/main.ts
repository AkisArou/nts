class Receiver {
  readonly value = 7;

  tag(_strings: TemplateStringsArray, value: number): number {
    if (value === 1) throw new RangeError("tag");
    return this.value;
  }
}

const receiver = new Receiver();
type Supplier = typeof receiver;
type Tag = Supplier["tag"];

function template(strings: TemplateStringsArray): TemplateStringsArray {
  return strings;
}

namespace Ambient {
  declare const receiver: Supplier;

  export function dot(value: number): number {
    return receiver.tag`a${value}`;
  }

  export function parentheses(value: number): number {
    return (receiver.tag)`a${value}`;
  }

  export function asAssertion(value: number): number {
    return (receiver.tag as Tag)`a${value}`;
  }

  export function angleAssertion(value: number): number {
    return (<Tag>receiver.tag)`a${value}`;
  }

  export function nonNull(value: number): number {
    return receiver.tag!`a${value}`;
  }

  export function satisfies(value: number): number {
    return (receiver.tag satisfies Tag)`a${value}`;
  }

  export function call(value: number): number {
    return (receiver.tag as Tag)(template`a`, value);
  }
}

export function dot(value: number): number {
  try { return Ambient.dot(value); } catch { return -1; }
}

export function parentheses(value: number): number {
  try { return Ambient.parentheses(value); } catch { return -1; }
}

export function asAssertion(value: number): number {
  try { return Ambient.asAssertion(value); } catch { return -1; }
}

export function angleAssertion(value: number): number {
  try { return Ambient.angleAssertion(value); } catch { return -1; }
}

export function nonNull(value: number): number {
  try { return Ambient.nonNull(value); } catch { return -1; }
}

export function satisfies(value: number): number {
  try { return Ambient.satisfies(value); } catch { return -1; }
}

export function call(value: number): number {
  try { return Ambient.call(value); } catch { return -1; }
}
