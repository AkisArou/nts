// The erased value is an array that holds the owner of the field.

class Box {
  value: number;
  data: unknown = null;
  constructor(value: number) { this.value = value; }
}

function link(box: Box): void {
  box.data = [box];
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
