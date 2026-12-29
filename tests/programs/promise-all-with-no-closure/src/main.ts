// `Promise.all` of a tuple in a program that writes no closure and receives no
// function. Each element is subscribed with a closure the compiler makes, and
// the program needs the slots it is called through
// (`hir/lower/signature_entries.rs`, `needs_closure_slots`): only a written
// closure was asked about, and the call was refused.
//
// The control needs no closure: an array of one kind is the runtime's own.

async function count(n: number): Promise<number> {
  return n + 1;
}

async function named(n: number): Promise<string> {
  return "n" + n;
}

export async function control(n: number): Promise<number> {
  const values = await Promise.all([count(n), count(n + 1)]);
  return values[0]! * 10 + values[1]!;
}

export async function mixed(n: number): Promise<string> {
  const [total, name] = await Promise.all([count(n), named(n)]);
  return name + ":" + total;
}
