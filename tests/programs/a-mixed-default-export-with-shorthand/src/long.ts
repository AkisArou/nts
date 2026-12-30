import { add as imported } from "./helper.ts";

enum Category { All = 6 }
const enum Flags { Active = 2 }
// TypeScript permits a const enum member as a value.
const active = Flags.Active;
class Example {
  static size(): number { return 3; }
}
namespace Tools {
  export function size(): number { return 5; }
}

let order = 0;
function mark(digit: number): number {
  order = order * 10 + digit;
  return order;
}

// The named imports cause evaluation even though nobody uses this default.
export default {
  first: mark(1),
  Category: Category,
  active: active,
  Example: Example,
  Tools: Tools,
  imported: imported,
  last: mark(2),
};

export function read(n: number): number {
  return order * 100 + imported(n) + Category.All + active + Example.size() + Tools.size();
}
