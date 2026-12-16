// Which loops read a string's units through one view of its header
// (`hir::string_units`), and which cannot because nothing proves the string
// is there when the loop is entered (`hir::reference_presence`).
//
// Every function below reads its string first inside its loop, so a view at
// the loop's entry needs the presence fact. `sum` is the control: a parameter
// only direct calls with strings reach. Each `absent*` function differs from
// it in one source of its string, which the fact must not trust.
//
// Each loop also stores (`keep`): a loop that stores nothing and reads only
// in range lets the backend's compiler keep the header in registers itself.
// `readOnly` differs from `recurse`'s loop in that alone, and is not viewed;
// `checkedReadOnly` reads past the string's end, where only the view can
// load the header before the loop, and is viewed.

// expect-ir: c llvm: units in loops of sum are viewed
// expect-ir: c llvm: units in loops of checkedReadOnly are viewed
// expect-ir: c llvm: units in loops of recurse are viewed
// expect-ir: c llvm: units in loops of guarded are viewed
// expect-ir: c llvm: units in loops of presentMapValue are viewed
// expect-ir: c llvm: units in loops of appended are viewed
// expect-ir: c llvm: units in loops of tick are viewed
// expect-ir: c llvm: units in loops of tock are viewed

const kept = [0, 0, 0, 0, 0, 0, 0, 0];
function keep(unit: number): number {
  kept[unit & 7] = unit;
  return unit;
}

function readOnly(s: string): number {
  let total = 0;
  for (let i = 0; i < s.length; i++) total += s.charCodeAt(i);
  return total;
}

function checkedReadOnly(s: string, limit: number): number {
  let total = 0;
  for (let i = 0; i < limit; i++) {
    const unit = s.charCodeAt(i);
    total += unit === unit ? unit : 1;
  }
  return total;
}

function sum(s: string, limit: number): number {
  let total = 0;
  for (let i = 0; i < limit; i++) total += keep(s.charCodeAt(i % s.length));
  return total;
}

// A throw-only branch before the loop, which native preparation moves into
// a function of its own: the view is planned on the blocks that remain.
function guarded(s: string, limit: number): number {
  if (s.length === 0) {
    throw new RangeError(limit > 100 ? "empty, with a long limit" : "empty: " + limit);
  }
  let total = 0;
  for (let i = 0; i < limit; i++) total += keep(s.charCodeAt(i % s.length));
  if (total < 0) throw new RangeError("a negative total: " + total);
  for (let i = 0; i < limit; i++) total += keep(s.charCodeAt(i % s.length));
  return total;
}

// Recursion: the parameter's only entries are this call and `main`'s.
function recurse(s: string, depth: number): number {
  let total = 0;
  for (let i = 0; i < s.length; i++) total += keep(s.charCodeAt(i));
  return depth === 0 ? total : total + recurse(s, depth - 1);
}

// A root's parameter: a caller outside the program may pass anything. The
// differential harness calls it with its own arguments, so its loop is
// bounded whatever `limit` it is given.
export function absentRoot(s: string, limit: number): number {
  const rounds = limit < 32 ? limit : 32;
  let total = 0;
  for (let i = 0; i < rounds; i++) total += keep(s.charCodeAt(i % s.length));
  return total;
}

// A callback's parameter: called through a function value.
const absentCallback = (s: string, limit: number): number => {
  let total = 0;
  for (let i = 0; i < limit; i++) total += keep(s.charCodeAt(i % s.length));
  return total;
};

// An array element.
function absentElement(words: string[], limit: number): number {
  const s = words[limit % words.length];
  let total = 0;
  for (let i = 0; i < limit; i++) total += keep(s.charCodeAt(i % s.length));
  return total;
}

// A `Map` value behind `??`: the test against `undefined` proves it, so this
// loop is viewed like `sum`'s.
function presentMapValue(names: Map<number, string>, limit: number): number {
  const s = names.get(1) ?? "x";
  let total = 0;
  for (let i = 0; i < limit; i++) total += keep(s.charCodeAt(i % s.length));
  return total;
}

// A `Set` element.
function absentSetElement(names: Set<string>, limit: number): number {
  let total = 0;
  for (const s of names) {
    for (let i = 0; i < limit; i++) total += keep(s.charCodeAt(i % s.length));
  }
  return total;
}

// A `catch` binding.
function absentCaught(limit: number): number {
  let total = 0;
  try {
    throw new Error("thrown");
  } catch (error) {
    const s = (error as Error).message;
    for (let i = 0; i < limit; i++) total += keep(s.charCodeAt(i % s.length));
  }
  return total;
}

// A value an `async` function resumes with: a function that suspends keeps
// every read where it is.
async function absentAwaited(text: Promise<string>, limit: number): Promise<number> {
  const s = await text;
  let total = 0;
  for (let i = 0; i < limit; i++) total += keep(s.charCodeAt(i % s.length));
  return total;
}

// A runtime helper's result outside the allowlist. (A join's own result is
// tested for null against the string limit, which proves it present.)
function absentHelper(parts: string[], limit: number): number {
  const s = parts.join("-").trimStart();
  let total = 0;
  for (let i = 0; i < limit; i++) total += keep(s.charCodeAt(i % s.length));
  return total;
}

// A field read before its constructor stores it, in a loop that runs no
// iteration: node never reads the string, and neither may the program.
class Early {
  readonly word: string;
  readonly result: number;
  constructor(word: string, rounds: number) {
    this.result = this.absentUnfilled(rounds) + this.passed(rounds);
    this.word = word;
  }
  passed(rounds: number): number {
    return absentFromHole(this.word, rounds);
  }
  absentUnfilled(rounds: number): number {
    let total = rounds;
    for (let round = 0; round < rounds; round++) {
      total += keep(this.word.charCodeAt(round));
    }
    return total;
  }
}

// A parameter a field read before its store reaches: `Early#passed` hands
// it the allocator's null, and `main` a string.
function absentFromHole(s: string, rounds: number): number {
  let total = 0;
  for (let round = 0; round < rounds; round++) total += keep(s.charCodeAt(round));
  return total;
}

// A cycle one absent input reaches: `ping` and `pong` call each other with
// their string, and `absentRoot2` enters the cycle with its own parameter.
function ping(s: string, depth: number): number {
  let total = 0;
  for (let i = 0; i < 3; i++) total += keep(s.charCodeAt(i % s.length));
  return depth === 0 ? total : total + pong(s, depth - 1);
}
function pong(s: string, depth: number): number {
  let total = 0;
  for (let i = 0; i < 3; i++) total += keep(s.charCodeAt(i % s.length));
  return depth === 0 ? total : total + ping(s, depth - 1);
}
export function absentRoot2(s: string): number {
  return ping(s, 2);
}

// The same cycle with nothing absent entering it keeps its presence.
function tick(s: string, depth: number): number {
  let total = 0;
  for (let i = 0; i < 3; i++) total += keep(s.charCodeAt(i % s.length));
  return depth === 0 ? total : total + tock(s, depth - 1);
}
function tock(s: string, depth: number): number {
  let total = 0;
  for (let i = 0; i < 3; i++) total += keep(s.charCodeAt(i % s.length));
  return depth === 0 ? total : total + tick(s, depth - 1);
}

// An append that consumes a uniquely owned string between two loops: each
// loop reads its own value, and the second view is made after the append.
function appended(n: number, limit: number): number {
  let s = "ab" + n;
  let total = 0;
  for (let i = 0; i < limit; i++) total += keep(s.charCodeAt(i % s.length));
  s += "cd";
  for (let i = 0; i < limit; i++) total += keep(s.charCodeAt(i % s.length));
  return total;
}

const rounds = [0].length - 1;
console.log(
  sum("hello", 12),
  readOnly("hello"),
  checkedReadOnly("hello", 12),
  recurse("abc", 3),
  guarded("guarded", 9),
  absentRoot("root", 6),
  [absentCallback].map((f) => f("callback", 9))[0],
  absentElement(["one", "two"], 7),
  presentMapValue(new Map([[1, "mapped"]]), 8),
  absentSetElement(new Set(["set", "items"]), 4),
  absentCaught(5),
  absentHelper(["a", "b", "c"], 6),
  new Early("word", rounds).result,
  absentFromHole("hole", 3),
  ping("pingpong", 3),
  absentRoot2("cycle"),
  tick("ticktock", 3),
  appended(7, 6),
  kept.join(""),
);
absentAwaited(Promise.resolve("awaited"), 5).then((total) => console.log(total));
