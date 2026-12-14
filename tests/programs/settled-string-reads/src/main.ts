// A settled string field is read once per object (`hir::cse`): out of a loop
// its object outlives, and once along a dominating chain. Each control
// differs from its case in one thing and keeps the read on every iteration.

/** The case: a scanner over a readonly source, with a call in the loop. */
class Scanner {
  readonly source: string;
  at = 0;
  seen = 0;
  constructor(source: string) {
    this.source = source;
  }
  note(code: number): void {
    this.seen += code & 1;
  }
  // Hoisted: `this.at` dereferences the receiver before the loop.
  sum(): number {
    let at = this.at;
    let total = 0;
    while (at < this.source.length) {
      const code = this.source.charCodeAt(at);
      this.note(code);
      total += code;
      at++;
    }
    this.at = at;
    return total;
  }
  // Twins: one read answers the chain.
  key(): number {
    const at = this.at;
    if (this.source.startsWith("ab", at)) return 1;
    if (this.source.startsWith("cd", at)) return 2;
    if (this.source.startsWith("ef", at)) return 3;
    return 0;
  }
}

/** Control: the field is written in the loop, so each iteration reads it. */
class Shrinking {
  text: string;
  constructor(text: string) {
    this.text = text;
  }
  drain(): number {
    let total = 0;
    while (this.text.length > 0) {
      total += this.text.charCodeAt(0);
      this.text = this.text.slice(1);
    }
    return total;
  }
}

/** Control: declared readonly, but a mutable alias writes it. */
class Aliased {
  readonly label: string;
  constructor(label: string) {
    this.label = label;
  }
  sum(rounds: number): number {
    let total = 0;
    for (let round = 0; round < rounds; round++) {
      total += this.label.charCodeAt(0);
      rewrite(this, round);
    }
    return total;
  }
}

function rewrite(target: { label: string }, round: number): void {
  target.label = round % 2 === 0 ? "z" : "y";
}

/** Control: a constructor's loop over its own receiver's field. */
class Built {
  readonly name: string;
  readonly total: number;
  constructor(parts: string[]) {
    this.name = "";
    let total = 0;
    for (const part of parts) {
      this.name = part;
      total += this.name.charCodeAt(0);
    }
    this.total = total;
  }
}

/**
 * The guard: a method the constructor calls before it stores the field. The
 * loop runs no iteration, so node never reads the string, and the moved read
 * loads a null pointer from a live object without following it.
 */
class Early {
  readonly word: string;
  readonly result: number;
  constructor(word: string, rounds: number) {
    this.result = this.scan(rounds);
    this.word = word;
  }
  scan(rounds: number): number {
    let total = rounds;
    for (let round = 0; round < rounds; round++) {
      total += this.word.charCodeAt(round);
    }
    return total;
  }
}

const scanner = new Scanner("abcdef");
console.log(scanner.sum(), scanner.seen, scanner.at);
scanner.at = 2;
console.log(scanner.key());
console.log(new Shrinking("xyz").drain());
console.log(new Aliased("q").sum(3));
console.log(new Built(["a", "bc", "d"]).total);
const zero = [0].length - 1;
const early = new Early("word", zero);
console.log(early.result, early.scan(2));
