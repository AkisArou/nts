// An object literal that fits two members of a union is built at its own type,
// so what it holds is too: one decision for both, or the inner object is laid
// out for a slot the outer one does not have.

type Marked = { p: { x: number; y?: number } };
type Counted = { p: { x: number }; q?: number };

function make(n: number): Marked | Counted {
  return { p: { x: n, y: n + 1 } };
}

export function both(n: number): string {
  const made = make(n);
  return `${"q" in made} ${JSON.stringify(made)}`;
}

/** Control: a key only one member has, which decides for the inner one too. */
function decided(n: number): Marked | Counted {
  return { p: { x: n }, q: n };
}

export function one(n: number): string {
  const made = decided(n);
  return `${"q" in made ? made.q : "none"} ${JSON.stringify(made)}`;
}
