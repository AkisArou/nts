// The same array construction already has its own function.
function printRecord(view: Uint32Array): void {
  console.log([{ value: 2 }, { value: 3 }][view[0]].value);
}

const view = new Uint32Array([1]);
if (view[0] === 0) {
  printRecord(view);
  throw 1;
}
console.log(view[0]);

export function read(): number {
  return view[0];
}
