import { slot as alias } from "./main.ts";

class Item {}

export function aliasedRead(n: number): Item | null {
  if (n > 0) return alias;
  return new Item();
}
