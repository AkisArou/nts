// **An element past a tuple's positions, for a parameter of another type.**
//
// The array holds numbers and the parameter a string, which the cast to
// `[number]` hides from the checker. The element was dropped and the parameter
// took its default: node prints `1,5` and nts printed `1,z`. A slot for a
// string cannot hold the number, so the call stops by name.
//
// The control is the first call, whose array ends where its type does.
function two(a = 0, b = "z"): string {
  return a + "," + b;
}
const parts: number[] = [1];
observe("as long", two(...(parts as [number])));
parts.push(5);
observe("longer", two(...(parts as [number])));
done();
