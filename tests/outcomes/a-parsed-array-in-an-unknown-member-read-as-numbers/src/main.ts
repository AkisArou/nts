// An `unknown` member of a typed parse is the untyped tree of its value, whose
// arrays hold tagged values. Read as a `number[]`, each tag was summed as a
// number: 1 for 6 on C and LLVM, a ClassCastException on the JVM. The cast stops
// the program by name.
//
// The control gives the member its type, which is the array's own reader.
interface Open {
  type: string;
  payload: unknown;
}
interface Typed {
  type: string;
  payload: number[];
}
const TEXT = '{"type":"sum","payload":[1,2,3]}';
function sum(values: number[]): number {
  let total = 0;
  for (const value of values) total += value;
  return total;
}
const typed: Typed = JSON.parse(TEXT);
observe("6", String(sum(typed.payload)));
const message: Open = JSON.parse(TEXT);
observe("6", String(sum(message.payload as number[])));
done();
