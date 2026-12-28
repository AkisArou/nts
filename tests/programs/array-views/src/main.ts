// Which loops index an array through one load of its element storage made
// before the loop (`hir::array_storage`).
//
// `Cloud#step` is awfy-nbody's shape: the header reads `this.particles` and
// its length, the body reads two elements and stores into their fields, and
// a `forEach` walks the array again. Nothing in either loop stores
// `particles` or resizes an array, so one view at each loop's entry serves
// every element read; the stores are why a view pays, since a field store may
// have moved the storage as far as C's alias rules know. `weighInto` roots its
// view at a module binding, and `scaleLiteral` at an array literal written in
// place, which is the writable path of a literal's storage. `listed` reads
// the module binding afresh in its body for an access that keeps its bounds
// check, so the check reads that array while the element comes through the
// view: the read must still be emitted. `Cloud#energy`
// is the control for where a view does not pay: it stores nothing in its
// loop, so the backend's compiler keeps the storage itself, and it is not
// viewed.

// expect-ir: c llvm: elements in loops of Cloud#step are viewed
// expect-ir: c llvm: elements in loops of weighInto are viewed
// expect-ir: c llvm: elements in loops of scaleLiteral are viewed
// expect-ir: c llvm: elements in loops of listed are viewed
// expect-ir: c llvm: elements in loops of Cloud#energy are not viewed

class Particle {
  x: number;
  v: number;
  mass: number;

  constructor(x: number, v: number, mass: number) {
    this.x = x;
    this.v = v;
    this.mass = mass;
  }
}

class Cloud {
  particles: Particle[];

  constructor(count: number) {
    this.particles = [];
    for (let i = 0; i < count; i += 1) {
      this.particles.push(new Particle(i * 1.5, 0.25 * i, 1 + (i % 3)));
    }
  }

  step(dt: number): void {
    for (let i = 0; i < this.particles.length; i += 1) {
      const a = this.particles[i];
      for (let j = i + 1; j < this.particles.length; j += 1) {
        const b = this.particles[j];
        const d = a.x - b.x;
        a.v -= d * b.mass * dt;
        b.v += d * a.mass * dt;
      }
    }
    this.particles.forEach((p) => {
      p.x += dt * p.v;
    });
  }

  energy(): number {
    let e = 0;
    for (let i = 0; i < this.particles.length; i += 1) {
      const p = this.particles[i];
      e += 0.5 * p.mass * p.v * p.v + p.x;
    }
    return e;
  }
}

export function simulate(count: number, steps: number): number {
  const cloud = new Cloud((count & 7) + 2);
  const rounds = steps & 15;
  for (let s = 0; s < rounds; s += 1) {
    cloud.step(0.01);
  }
  return cloud.energy();
}

const weights: number[] = [0.5, 1.5, 2.5, 3.5, 4.5];

class Total {
  sum = 0;
  count = 0;
}

function weighInto(total: Total, seed: number): void {
  for (let i = 0; i < weights.length; i += 1) {
    total.sum += weights[i] * seed;
    total.count += 1;
  }
}

export function weigh(seed: number): number {
  const total = new Total();
  weighInto(total, seed);
  weighInto(total, seed + 1);
  return total.sum + total.count;
}

function scaleLiteral(total: Total, seed: number): number {
  const xs = [1, 2, 3, 4, 5, 6];
  for (let i = 0; i < xs.length; i += 1) {
    xs[i] = xs[i] * seed + i;
    total.sum += xs[i];
  }
  return xs[0] + xs[5];
}

export function scale(seed: number): number {
  const total = new Total();
  const ends = scaleLiteral(total, seed);
  return ends + total.sum;
}

function listed(seed: number): string {
  let out = "[";
  for (let i = 0; i < weights.length; i++) {
    if (i !== 0) out += ",";
    out += String(weights[i]! + (seed & 0));
  }
  return out + "]";
}

export function list(seed: number): number {
  const text = listed(seed);
  return text.length * 1000 + text.charCodeAt(text.length - 2);
}
