// run: check
// #1458. Node reads the missing optional member as undefined and prints
// false, true, true. The compiled array's structural read aborts.
// The control, an-optional-member-present-through-a-structural-cast, changes
// only the first input to an object with a callable "@@iterator" member.
function hasIterator(value: unknown): boolean {
  if (value === null || typeof value !== "object") {
    return false;
  }
  const record = value as { ["@@iterator"]?: unknown };
  const method = record["@@iterator"];
  return typeof method === "function";
}

console.log(hasIterator([1, 2]));
console.log(!hasIterator({ "@@iterator": 1 }));
console.log(!hasIterator("s"));
