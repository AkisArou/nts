// Two classes of one shape share a layout; each keeps its own identity.
//
// `Left` and `Right` have the same fields, the same base and no methods, so
// `Layout::same_shape` merges their layouts (it compares a row's entries, not
// how long a dense row happened to be). `instanceof` must still tell them
// apart, and apart from the record of the same shape.
class Left {
  size = 1;
}
class Right {
  size = 1;
}
class Shaped {
  size = 2;
  area(): number {
    return this.size * 2;
  }
}
const record = { size: 3 };
function describe(value: object): string {
  const parts: string[] = [];
  if (value instanceof Left) parts.push("Left");
  if (value instanceof Right) parts.push("Right");
  if (value instanceof Shaped) parts.push("Shaped");
  return parts.length === 0 ? "none" : parts.join("+");
}
const values: object[] = [new Left(), new Right(), new Shaped(), record];
for (const value of values) {
  console.log(describe(value));
}
const left = new Left();
const right = new Right();
right.size = 5;
console.log(`${left.size} ${right.size} ${new Shaped().area()} ${record.size}`);
