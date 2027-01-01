interface Row { alpha: number; beta: number; name: string }

function read(row: Row, key: string): string {
  // @ts-expect-error The input text can supply keys outside Row.
  const value: unknown = row[key];
  return value === undefined ? "missing"
    : typeof value === "number" ? "n" + value
    : typeof value === "string" ? "s" + value : "other";
}

function write(row: Row, key: string, value: number | string): void {
  // @ts-expect-error The key can name a declared slot or a retained property.
  row[key] = value;
}

function remove(row: Row, key: string): boolean {
  // @ts-expect-error The key can name a retained property absent from Row.
  return delete row[key];
}

function ask(row: Row, key: string): string {
  return read(row, key) + ":" + (key in row) + ":" + Object.hasOwn(row, key);
}

function show(row: Row): string {
  return Object.keys(row).join(",") + ":" + JSON.stringify(row);
}

function parse(n: number): Row {
  return JSON.parse(n === 1
    ? '{"beta":6,"extra":9,"alpha":5,"name":"c"}'
    : '{"name":"d","alpha":7,"extra":"z","beta":8}');
}

export function throughReferences(n: number): string {
  const row = parse(n);
  const alias = row;
  const holder = { row };
  const rows = [row];
  const before = ask(alias, "extra") + "/" + ask(holder.row, "beta")
    + "/" + ask(rows[0]!, "absent");
  write(holder.row, "extra", "replacement-" + n);
  write(rows[0]!, "alpha", 40);
  write(alias, "later", 17);
  const changed = ask(row, "extra") + "/" + show(row);
  const removed = remove(holder.row, "extra") && remove(alias, "absent");
  const after = ask(rows[0]!, "extra") + "/" + show(row);
  write(alias, "extra", "again");
  return before + "/" + changed + "/" + removed + "/" + after + "/" + show(row);
}

export function orderedOrLiteral(n: number): string {
  const row: Row = n === 1 ? JSON.parse('{"alpha":5,"beta":6,"name":"c"}')
    : { alpha: 7, beta: 8, name: "d" };
  write(row, "beta", n);
  return ask(row, "beta") + "/" + ask(row, "extra") + "/" + show(row);
}

interface Payload { id: number }

function readPayload(payload: Payload, key: string): string {
  // @ts-expect-error The computed read is the only observer of extra keys.
  const value: unknown = payload[key];
  return typeof value === "string" ? value : "missing";
}

export function readOnly(n: number): string {
  const value: Payload = JSON.parse(n === 1 ? '{"id":5,"label":"kept"}' : '{"id":6}');
  return readPayload(value, "label");
}

interface OptionalRow { title: string; score?: number }

function removeOptional(row: OptionalRow, key: string): boolean {
  // @ts-expect-error The run-time key selects the optional property.
  return delete row[key];
}

function hasOptional(row: OptionalRow, key: string): boolean {
  return Object.hasOwn(row, key);
}

export function deleteOptional(n: number): string {
  const row: OptionalRow = JSON.parse(n === 1
    ? '{"score":6,"title":"c","extra":9}'
    : '{"title":"d","extra":9}');
  const before = hasOptional(row, "score");
  const removed = removeOptional(row, "score");
  return "" + before + "/" + removed + "/" + hasOptional(row, "score") + "/" + JSON.stringify(row);
}

function deleteThroughChain(holder: { row: Row } | undefined, key: string): boolean {
  // @ts-expect-error The input text can supply keys outside Row.
  return delete holder?.row[key];
}

export function throughOptionalChain(n: number): string {
  const row = parse(n);
  const holder = n === 1 ? { row } : undefined;
  return "" + deleteThroughChain(holder, "extra") + "/" + show(row);
}
