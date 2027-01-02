// As `a-literal-beside-a-class-whose-method-is-replaced`, where the program writes a
// member it does not name. `put` is refused for that write. The literal is not: it
// stays at the interface, and `read` answers.
interface Writer { write(text: string): void; close(): void }
class Forward {
  to: Writer | undefined;
  count = 0;
  constructor(to: Writer | undefined) { this.to = to; }
  write(text: string): void { this.to!.write(text); this.count++; }
  close(): void { this.count = 0; }
}

export function put(object: any, key: string, value: any): void { object[key] = value; }

const held: unknown[] = [new Forward(undefined), 3];
function isWriter(value: unknown): value is Writer {
  return typeof value === "object" && value !== null && "missing" in value;
}

function collected(text: string): string {
  let output = "";
  const writer: Writer = { write(part: string): void { output += part; }, close(): void { output += "."; } };
  new Forward(writer).write(text);
  writer.close();
  for (const one of held) if (isWriter(one)) one.close();
  return output;
}

export function read(n: number): string { return collected("a" + n) + held.length; }
