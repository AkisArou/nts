// Own-key observers agree on the same plain object, including its extra
// values. The control reads the declared slots of exactly the same texts.

interface Row { alpha: number; beta: string; }

function document(n: number): string {
  if (n === 0) return '{"alpha":1,"beta":"a"}';
  if (n === 1) return '{"alpha":1,"extra":{"enabled":true},"beta":"a"}';
  if (n === 2) return '{"beta":"b","alpha":2}';
  if (n === 3) return '{"beta":"first","alpha":3,"beta":"last","extra":false,"extra":null}';
  if (n === 4) return '{"9":9,"beta":"c","01":true,"2":2,"alpha":4,"4294967295":false,"0":0}';
  return '{"alpha":5,"__proto__":8,"\u0062eta":"d"}';
}

export function observe(n: number): string {
  const row: Row = JSON.parse(document(n));
  let iterated = "";
  for (const key in row) iterated += "," + key;
  const copy = { ...row };
  row.alpha += 10;
  const hasExtra = "extra" in row;
  const inherited = "toString" in row;
  return Object.keys(row).join(",") + ":" + JSON.stringify(Object.values(row))
    + ":" + JSON.stringify(Object.entries(row)) + ":" + iterated
    + ":" + hasExtra + Object.hasOwn(row, "extra") + inherited + Object.hasOwn(row, "toString")
    + ":" + JSON.stringify(row) + ":" + JSON.stringify(copy);
}

export function overlay(n: number): string {
  const row: Row = JSON.parse(document(n));
  const result = { before: 1, ...row, alpha: 30, after: 2 };
  return Object.keys(result).join(",") + ":" + JSON.stringify(result);
}

type Shape = { kind: "circle"; radius: number } | { kind: "rectangle"; width: number };

export function tagged(n: number): string {
  const shape: Shape = JSON.parse(n === 1
    ? '{"radius":3,"kind":"circle","label":"A"}'
    : '{"width":7,"kind":"rectangle","label":"B"}');
  const size = shape.kind === "circle" ? shape.radius : shape.width;
  return Object.keys(shape).join(",") + ":" + size;
}
