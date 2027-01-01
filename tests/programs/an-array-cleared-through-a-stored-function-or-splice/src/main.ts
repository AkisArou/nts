// A scratch array holds names before it is cleared through an unknown[] name.
class Bag {
  items: any = [];

  spliceClear(): void {
    (this.items as unknown[]).splice(0);
  }

  lengthClear(): void {
    (this.items as unknown[]).length = 0;
  }
}

const wipe = (items: unknown[]): void => {
  items.length = 0;
};

function filled(n: number): Bag {
  const bag = new Bag();
  (bag.items as string[]).push("a", `n${n}`);
  return bag;
}

function refill(bag: Bag): string {
  const items = bag.items as string[];
  const length = items.length;
  items.push("b");
  return `${length} ${items.join("+")}`;
}

export function throughStorage(n: number): string {
  const bag = filled(n);
  const functions = [wipe];
  for (const clear of functions) clear(bag.items as unknown[]);
  return refill(bag);
}

export function directControl(n: number): string {
  const bag = filled(n);
  wipe(bag.items as unknown[]);
  return refill(bag);
}

export function discardedSplice(n: number): string {
  const bag = filled(n);
  bag.spliceClear();
  return refill(bag);
}

export function lengthControl(n: number): string {
  const bag = filled(n);
  bag.lengthClear();
  return refill(bag);
}
