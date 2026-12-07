let trace = 0;
let conversions = 0;

function note(order: number, value: number): number {
  trace = trace * 10 + order;
  return value;
}

class MessagePart {
  toString(): string {
    conversions++;
    trace = trace * 10 + 2;
    return "object";
  }
}

function throwNumbers(n: number, value: number): never {
  throw new Error(`numbers ${n | 0} / ${value} Ω`);
}

function throwWithObject(n: number): never {
  throw new Error(`parts ${note(1, n)} / ${new MessagePart()} / ${note(3, -n)}`);
}

export function coldNumbers(n: number): string {
  const selector = (n | 0) & 3;
  const value = selector === 0 ? -0 : selector === 1 ? NaN : selector === 2 ? 1e100 : -0.125;
  try {
    throwNumbers(n, value);
  } catch (error) {
    return error instanceof Error ? error.message : "unexpected exception";
  }
}

export function coldObjectOrder(n: number): string {
  trace = 0;
  conversions = 0;
  try {
    throwWithObject(n);
  } catch (error) {
    const message = error instanceof Error ? error.message : "unexpected exception";
    return trace + "/" + conversions + "/" + message;
  }
}

export function ordinary(n: number): string {
  return `numbers ${n | 0} / ${n} Ω`;
}
