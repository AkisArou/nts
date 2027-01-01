type Read = (value: string) => string;

function invoke(callback: Read, value: string): string {
  return callback(value);
}

function forward(callback: Read, value: string): string {
  return invoke(callback, value);
}

function dispatch(
  callback: (next: Read, value: string) => string,
  next: Read,
  value: string,
): string {
  return callback(next, value);
}

function direct(value: string): string {
  return String(value);
}

class Reader {
  static show(value: string): string {
    return String(value);
  }
}

function run(key: string, choose: boolean): void {
  const record: Record<string, string> = { present: "here" };
  const entry = record[key];

  console.log("direct", direct(entry));
  console.log("one", invoke(value => String(value), entry));
  console.log("two", forward(value => String(value), entry));
  console.log("dispatch", dispatch((next, value) => next(value), value => String(value), entry));

  const first: Read = value => String(value);
  const second: Read = value => "[" + String(value) + "]";
  const stored: Read = choose ? first : second;
  console.log("stored", invoke(stored, entry));
  const holder = { stored };
  console.log("field", invoke(holder.stored, entry));
  console.log("tag", invoke((value: unknown) => typeof value, entry));

  console.log("method", invoke(Reader.show, entry));
  console.log("return", String(invoke(value => value, entry)));

  [entry].forEach(value => console.log("forEach", String(value)));
  console.log("map", [entry].map(value => String(value)).join(","));
  console.log("reduce", ["!"].reduce((held, value) => String(held) + value, entry));
}

run("present", true);
run("absent", true);
run("absent", false);
export {};
