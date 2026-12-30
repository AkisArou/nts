// expect-ir: llvm: count end-relative loops in Cloud#advance == 1
// expect-ir: llvm: count end-relative loops in Cloud#advanceWithOuterStore == 0

class Body {
  x: number;
  velocity: number;

  constructor(x: number) {
    this.x = x;
    this.velocity = x * 0.125;
  }
}

class Cloud {
  bodies: Body[];

  constructor(count: number) {
    this.bodies = [];
    for (let i = 0; i < count; i += 1) {
      this.bodies.push(new Body(i * 1.5));
    }
  }

  advance(dt: number): void {
    let i = 0;
    while (i < this.bodies.length) {
      const left = this.bodies[i];
      const next = i + 1;
      for (let j = next; j < this.bodies.length; j += 1) {
        const right = this.bodies[j];
        const change = (left.x - right.x) * dt;
        left.velocity -= change;
        right.velocity += change;
      }
      i = next;
    }
  }

  advanceWithOuterStore(dt: number): void {
    for (let i = 0; i < this.bodies.length; i += 1) {
      const left = this.bodies[i];
      left.velocity += dt;
      for (let j = i + 1; j < this.bodies.length; j += 1) {
        const right = this.bodies[j];
        const change = (left.x - right.x) * dt;
        left.velocity -= change;
        right.velocity += change;
      }
    }
  }

  checksum(): number {
    let result = 0;
    for (let i = 0; i < this.bodies.length; i += 1) {
      result = 7 * result + this.bodies[i].velocity;
    }
    return result;
  }
}

// Include empty and singleton arrays, as well as arrays with several pairs.
export function compare(seed: number): number {
  let result = 0;
  for (let count = 0; count <= 6; count += 1) {
    const normal = new Cloud(count);
    const control = new Cloud(count);
    const dt = 0.0625 * ((seed & 7) + count + 1);
    normal.advance(dt);
    control.advanceWithOuterStore(dt);
    result = 11 * result + normal.checksum() + 3 * control.checksum();
  }
  return result;
}
