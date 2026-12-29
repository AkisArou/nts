// An object literal written into a union from inside another literal is
// built at the arm its discriminant selects, as one written into a
// declaration is. Built at its own type, the
// `seq` literal below held `steps` as an array of its own `emit` records where
// its arm holds an array of erased values, and the narrowing that read it back
// as the arm read pointers as erased values: a segmentation fault on C
// (tests/typescript/recursive-type-routes/unions-mutual-expr-stmt-leaves.ts).
// The control is the same tree with each nested literal declared at its
// union first, which builds it at its arm through the declaration.

type Expr = { kind: "lit"; value: number } | { kind: "block"; stmt: Stmt };
type Stmt = { kind: "emit"; expr: Expr } | { kind: "seq"; steps: Stmt[] };

function values(e: Expr): number[] {
  if (e.kind === "lit") return [e.value];
  return fromStmt(e.stmt);
}

function fromStmt(s: Stmt): number[] {
  if (s.kind === "emit") return values(s.expr);
  const out: number[] = [];
  for (const step of s.steps) out.push(...fromStmt(step));
  return out;
}

function spell(xs: number[]): string {
  let text = "";
  for (const x of xs) text += (Object.is(x, -0) ? "-0" : String(x)) + ";";
  return text;
}

/** A literal as a property's value, two levels down. */
export function nested(seed: number): string {
  const expr: Expr = { kind: "block", stmt: { kind: "seq", steps: [{ kind: "emit", expr: { kind: "lit", value: -seed } }, { kind: "emit", expr: { kind: "lit", value: seed / 0 } }] } };
  return spell(values(expr));
}

export function nestedControl(seed: number): string {
  const first: Expr = { kind: "lit", value: -seed };
  const second: Expr = { kind: "lit", value: seed / 0 };
  const one: Stmt = { kind: "emit", expr: first };
  const two: Stmt = { kind: "emit", expr: second };
  const steps: Stmt[] = [one, two];
  const stmt: Stmt = { kind: "seq", steps };
  const expr: Expr = { kind: "block", stmt };
  return spell(values(expr));
}
