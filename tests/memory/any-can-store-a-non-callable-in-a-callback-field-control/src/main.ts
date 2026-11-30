// The control stores a closure that captures the owner.

class Box {
  value: number;
  callback: (() => void) | null = null;
  constructor(value: number) { this.value = value; }
}

// A user-defined narrowing can license an unerase without checking the tag.
function isCallback(value: any): value is () => void {
  return value !== null;
}

function link(box: Box): void {
  const a: any = () => { box.value += 1; };
  if (isCallback(a)) {
    const f: () => void = a;
    box.callback = f;
  }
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
