// An append to a module binding refused past the string limit, caught, and the
// binding read and appended to again: at module scope and in `work`.
//
// `s += HALF` would make 536,870,893 units, past node's 536,870,888, and
// throws a RangeError. The refusing append gives back the string it was
// handed. The `catch` is a jump inside the function, so the load of `s` is not
// taken across it: the binding keeps its own reference, the append is handed
// one of its own, and after the throw the binding still holds the string it
// held before. Node answers the same from the same binding.

const HALF = "x".repeat(268435446);

let s = HALF + "a";
let caughtAtLoad = 0;
try {
  s += HALF;
} catch (error) {
  caughtAtLoad = error instanceof RangeError ? 1 : 0;
}
s += "b";
const atLoad = s.length * 4 + caughtAtLoad * 2 + (s.charCodeAt(s.length - 2) === 97 ? 1 : 0);

export function work(seed: number): number {
  s = HALF + String.fromCharCode(96 + seed);
  if (s.charCodeAt(s.length - 1) !== 96 + seed) {
    return -1;
  }
  let caught = 0;
  try {
    s += HALF;
  } catch (error) {
    caught = error instanceof RangeError ? 1 : 0;
  }
  s += "y";
  const answer = s.length * 4 + caught * 2 + (s.charCodeAt(s.length - 2) === 96 + seed ? 1 : 0);
  return answer === atLoad ? answer : -2;
}
