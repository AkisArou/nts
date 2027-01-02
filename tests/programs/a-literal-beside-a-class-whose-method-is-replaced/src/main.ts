// A literal with methods that capture, at an interface a class may arrive at too,
// and a method the program assigns. The literal was laid out at its own type,
// whose table row cannot say what the assignment put there: the assignment, or
// the literal, was refused. The control assigns no method.
interface Writer { write(text: string): void; close(): void }
class Forward {
  to: Writer | undefined;
  count = 0;
  constructor(to: Writer | undefined) { this.to = to; }
  write(text: string): void { this.to!.write(text); this.count++; }
  close(): void { this.count = 0; }
}

function replace(writer: Writer, by: (text: string) => void): void { writer.write = by; }

const held: unknown[] = [new Forward(undefined), 3];
function isWriter(value: unknown): value is Writer {
  return typeof value === "object" && value !== null && "missing" in value;
}

function collected(text: string): string {
  let output = "";
  const writer: Writer = { write(part: string): void { output += part; }, close(): void { output += "."; } };
  replace(writer, (part) => { output += "[" + part + "]"; });
  new Forward(writer).write(text);
  writer.close();
  for (const one of held) if (isWriter(one)) one.close();
  return output;
}

export function read(n: number): string { return collected("a" + n) + held.length; }
