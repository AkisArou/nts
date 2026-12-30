// Array.of treats a single number as an element. The literal is the control.

export function one(value: number): string {
  const values = Array.of(value);
  return values.length + ":" + values.join(",");
}

export function literal(value: number): string {
  const values = [value];
  return values.length + ":" + values.join(",");
}

export function many(value: number): string {
  const values = Array.of("start", String(value), "end");
  const spread = Array.of(...values);
  spread[0] = "copy";
  return values.join(",") + ":" + spread.join(",") + ":" + Array.of<number>().length;
}
