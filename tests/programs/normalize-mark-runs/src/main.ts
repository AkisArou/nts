// `normalize` over long runs of combining marks. JavaScript sets no
// stream-safe limit, so a run can be any length: marks arriving out of
// canonical order must come out sorted by class, stably, and the base letter
// composes with each mark nothing between them blocks. The runs are 10,000
// marks long, and some cross the runtime's output buffer (256 units on the
// stack, then each doubling) inside a run, at a copied run of starters, and
// inside a segment being composed. Each answer is printed as its length and
// a digest of its units.

const digest = (s: string): string => {
  let h = 0x811c9dc5 | 0;
  for (let i = 0; i < s.length; i++) {
    h = Math.imul(h ^ s.charCodeAt(i), 0x01000193);
  }
  return String(s.length) + ":" + (h >>> 0).toString(16);
};

const FORMS = ["NFC", "NFD", "NFKC", "NFKD"];

// Classes 230, 230, 220, 220, 216, 202, 10, 1, 230 and 220: out of order,
// and several marks share a class, whose order the sort must keep.
const MARKS = "\u0301\u0300\u0323\u0324\u031B\u0327\u05B0\u0334\u0302\u0325";

function run(count: number): string {
  let marks = "";
  while (marks.length < count) {
    marks += MARKS;
  }
  return marks.substring(0, count);
}

function every(s: string): string {
  const out: string[] = [];
  for (const form of FORMS) {
    out.push(digest(s.normalize(form)));
  }
  return out.join(" ");
}

// Computed once: node's own normalizer is quadratic in a reverse-ordered
// run (about 75 ms a call at 10,000 marks), and the oracle calls each export
// for every seed.
let longAnswer = "";

export function long(seed: number): string {
  const tag = (seed | 0) & 1;
  if (longAnswer === "") {
    const marks = run(10000);
    longAnswer = [
      every("e" + marks),
      every("x" + marks + "y"),
      every(marks + "e"),
    ].join(";");
  }
  return longAnswer + ";" + String(tag);
}

export function crossing(seed: number): string {
  const tag = (seed | 0) & 1;
  const out: string[] = [];
  for (const count of [255, 256, 257, 511, 512, 513]) {
    out.push(every("a" + run(count) + "b"));
  }
  // A copied run of starters ending at the buffer's edge, then a mark.
  for (const count of [240, 254, 255, 256, 270]) {
    out.push(every("z".repeat(count) + "\u1EB9\u0301"));
  }
  // Decompositions that outgrow the buffer, and segments composed across it.
  out.push(every("\u00E9".repeat(200)));
  out.push(every("\uD55C".repeat(150)));
  out.push(every("\u1EB9\u0301".repeat(120)));
  out.push(every("\u1E9B\u0323".repeat(130)));
  out.push(String(tag));
  return out.join(";");
}
