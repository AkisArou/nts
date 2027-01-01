// **An object's method that holds what is around it is a closure, and carries a
// `throw` as one does.**
//
// A call inside a `try` runs the copy of a closure that hands a `throw` back,
// and that copy calls the copies of what it calls. Which copies those are was
// asked of arrows and `function` expressions only, so a method written
// `{ next() { … } }` had none and the program stopped at the call.
//
// `method` to `taken` share a function that neither `arrow` nor `closed` calls:
// those two give what they call its copy, whoever else calls it.
//
//   arrow    the control: the same body, written as an arrow
//   method   a method called through an interface
//   walked   an iterator's `next`, stepped by a loop
//   awaited  the same, stepped by a `for await`
//   taken    the same, by a pattern and by `Array.from`
//   closed   a `return` that throws as the loop closes the iterator
function named(at: number): string {
  if (at > 2) throw new RangeError(`no ${at}`);
  return `s${at}`;
}
function numbered(at: number): string {
  if (at > 2) throw new RangeError(`no number ${at}`);
  return `n${at}`;
}
function count(n: number): number {
  return Math.abs(Math.trunc(n)) % 5;
}
function said(error: unknown): string {
  return error instanceof RangeError ? error.message : "other";
}

interface Named {
  name(): string;
}
function byArrow(from: number): Named {
  let at = from;
  return { name: () => named(++at) };
}
function byMethod(from: number): Named {
  let at = from;
  return {
    name() {
      return numbered(++at);
    },
  };
}

export function arrow(n: number): string {
  const held = byArrow(count(n));
  try {
    return `${held.name()} ${held.name()}`;
  } catch (error) {
    return said(error);
  }
}

export function method(n: number): string {
  const held = byMethod(count(n));
  try {
    return `${held.name()} ${held.name()}`;
  } catch (error) {
    return said(error);
  }
}

class Names {
  last: number;
  constructor(last: number) {
    this.last = last;
  }
  [Symbol.iterator]() {
    const last = this.last;
    let at = 0;
    return {
      next() {
        at++;
        return { value: at > last ? "" : numbered(at), done: at > last };
      },
    };
  }
}

export function walked(n: number): string {
  let text = "";
  try {
    for (const name of new Names(count(n))) text += `${name} `;
  } catch (error) {
    text += said(error);
  }
  return text;
}

export async function awaited(n: number): Promise<string> {
  let text = "";
  try {
    for await (const name of new Names(count(n))) text += `${name} `;
  } catch (error) {
    text += said(error);
  }
  return text;
}

export function taken(n: number): string {
  let text = "";
  try {
    const [, second = "none"] = new Names(count(n));
    text += `${second} `;
    text += Array.from(new Names(count(n))).join(" ");
  } catch (error) {
    text += said(error);
  }
  return text;
}

class Closing {
  last: number;
  constructor(last: number) {
    this.last = last;
  }
  [Symbol.iterator]() {
    const last = this.last;
    return {
      next() {
        return { value: named(1), done: false };
      },
      return() {
        return { value: named(last), done: true };
      },
    };
  }
}

export function closed(n: number): string {
  let text = "";
  try {
    for (const name of new Closing(count(n))) {
      text += `${name} `;
      break;
    }
    text += "after";
  } catch (error) {
    text += said(error);
  }
  return text;
}
