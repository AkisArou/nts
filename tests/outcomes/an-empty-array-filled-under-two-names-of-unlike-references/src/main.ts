// **Stops by name, where it read a string as an object.** One empty array is
// filled through a `string[]` name and a `Point[]` name. Both keep a pointer per
// slot, so each store fits, and `points[0]!.x` read a number out of the string's
// memory (#1961). `both` reads each slot under the name it was filled through, so
// it happened to answer right; an array that holds both contradicts one of its
// two types, and the store that makes it so stops whatever is read after.
//
//     an array read as one of objects whose elements are not held as objects
//
// What lifts it is a check of each element that is read.
//
// The control fills an array of each.
interface Point {
  x: number;
}

function both(texts: unknown, others: unknown): string {
  const strings = texts as string[];
  const points = others as Point[];
  strings.push("hello");
  points.push({ x: 7 });
  return `${points.length} ${points[points.length - 1]!.x} ${strings[0]}`;
}

function crossed(value: unknown): string {
  const strings = value as string[];
  const points = value as Point[];
  strings.push("hello");
  points.push({ x: 7 });
  return String(points[0]!.x);
}

const one: any[] = [];
const other: any[] = [];
observe("apart", both(one, other));
const shared: any[] = [];
observe("both", both(shared, shared));
const wrong: any[] = [];
observe("crossed", crossed(wrong));
done();
