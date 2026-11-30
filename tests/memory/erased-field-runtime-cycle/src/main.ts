// The typed array's at() tags its reference in the runtime.

class Box {
  value: number;
  data: unknown = null;
  constructor(value: number) { this.value = value; }
}

function link(box: Box): void {
  const source: (Box | null)[] = [box, null];
  box.data = source.at(0);
}

export function work(n: number): number {
  const boxes: Box[] = [];
  for (let i = 0; i < 4 + n; i++) {
    const box = new Box(i);
    boxes.push(box);
    link(box);
  }
  let total = 0;
  for (let i = 0; i < boxes.length; i++) {
    total = total + boxes[i].value;
  }
  return total;
}
