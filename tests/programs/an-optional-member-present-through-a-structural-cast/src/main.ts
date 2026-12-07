// Control for an-optional-member-absent-from-an-array-aborts. The first
// receiver supplies an "@@iterator" member, and node prints true, true, true.
function hasIterator(value: unknown): boolean {
  if (value === null || typeof value !== "object") {
    return false;
  }
  const record = value as { ["@@iterator"]?: unknown };
  const method = record["@@iterator"];
  return typeof method === "function";
}

console.log(hasIterator({ "@@iterator": () => 1 }));
console.log(!hasIterator({ "@@iterator": 1 }));
console.log(!hasIterator("s"));
