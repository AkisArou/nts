var using, of = [[9], [8], [7]], assigned = [], declared = [];
const wasUndefined = typeof using === "undefined";

for (using of of [0, 1, 2]) {
  assigned.push(using);
}

for (const value of of [0, 1, 2]) {
  declared.push(value);
}

/** @returns {number} */
export function results() {
  return 100 * Number(wasUndefined) + 10 * Number(assigned[0] === 7) + Number(declared[0] === 7);
}
