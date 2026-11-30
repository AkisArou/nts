// An erased field holding only numbers or null leaves the callback array acyclic.
class Box {
  data: unknown;
  value: number;
  constructor(value: number) {
    this.data = value < 0 ? value : null;
    this.value = value;
  }
}

export function work(seed: number): number {
  const box = new Box(seed);
  const values: any[] = [box.value, seed + 1];
  const listeners: ((value: any) => number)[] = [
    (value: number): number => value + 3,
    (value: number): number => value - 3,
  ];
  let total = 0;
  for (let i = 0; i < 16; i++) {
    total += listeners[i & 1](values[i & 1]);
  }
  const data = box.data;
  return typeof data === "number" ? total + data : total;
}
