interface Row { alpha: number; beta: number; name: string }

function ask(row: Row, key: string): string {
  // @ts-expect-error This key can also be absent from Row.
  const value: unknown = row[key];
  const text = typeof value === "number" ? "n" + value : "missing";
  return text + ":" + (key in row) + ":" + Object.hasOwn(row, key);
}

function write(row: Row, key: string, value: number): void {
  // @ts-expect-error The slot is selected by the run-time key.
  row[key] = value;
}

export function literal(n: number): string {
  const row: Row = { alpha: 5, beta: 6, name: "c" };
  write(row, "beta", n);
  return ask(row, "beta") + "/" + ask(row, "extra") + "/"
    + Object.keys(row).join(",") + ":" + JSON.stringify(row);
}
