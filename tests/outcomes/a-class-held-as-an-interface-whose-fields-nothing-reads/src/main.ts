// An interface may declare a field that nothing reads through it. The classes
// held there are still themselves: `alone` puts one class there, which built no
// program at all, and `pick` puts one of two there.

interface Tagged {
  tag: string;
}
interface Named {
  title: string;
}
class Left {
  static tag = "left";
}
class Right {
  static tag = "right";
}
class Only {
  static title = "only";
}

function pick(from: Tagged[], n: number): Tagged {
  return from[n & 1];
}

function isIt(held: Named, other: unknown): boolean {
  return held === other;
}

export function oneOfTwo(n: number): string {
  const held = pick([Left, Right], n);
  return [held === Left, held === Right, Left.tag, Right.tag].join();
}

export function alone(n: number): string {
  return [isIt(Only, Only), isIt(Only, n), Only.title].join();
}
