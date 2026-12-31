// `kind` asks for five classes of one shape. Which of them can pass is decided
// by what the finished program makes: `Refused`'s one maker is refused (`eval`
// is never compiled), `Apart`'s object is taken apart where it is made, and
// `Chained`'s one maker is in the arm only an `Apart` reaches. `Kept` is made
// and kept, and `Hosted` is published: a host makes one through its factory.
class Base {
  held: number;
  constructor(held: number) {
    this.held = held;
  }
}
class Refused extends Base {}
class Apart extends Base {}
class Chained extends Base {}
class Kept extends Base {}
export class Hosted extends Base {
  twice(): number {
    return this.held * 2;
  }
}

const kept: Base[] = [];

export function refusedMaker(held: number): number {
  return kept.push(eval("0") ? new Refused(held) : new Refused(1));
}

export function takenApart(held: number): number {
  const apart = new Apart(held);
  return apart.held + 1;
}

export function kind(value: unknown): number {
  if (value instanceof Refused) return value.held + 1;
  if (value instanceof Apart) return kept.push(new Chained(value.held));
  if (value instanceof Chained) return value.held + 3;
  if (value instanceof Kept) return value.held + 4;
  return value instanceof Hosted ? value.held + 5 : 0;
}

export function keep(held: number): number {
  kept.push(new Kept(held));
  return kind(kept[0]);
}
