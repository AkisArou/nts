type F = (x?: unknown) => number;
abstract class Maker {
  abstract make(f: F): number;
}
class One extends Maker { make(f: F): number { return f(); } }
function count(...args: unknown[]): number {
  return args.length;
}
export function total(maker: Maker, n: number): number {
  if (n < 0) throw new RangeError("negative");
  return maker.make((): number => n);
}
export function run(f: F): number {
  return f();
}
export function counted(): number {
  return run(count);
}
