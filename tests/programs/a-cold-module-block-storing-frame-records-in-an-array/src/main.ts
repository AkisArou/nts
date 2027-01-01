// A doomed module block must stay in the module when it stores frame
// records in an array whose lifetime the outlined helper cannot prove.
const view = new Uint32Array([1]);
if (view[0] === 0) {
  console.log([{ value: 2 }, { value: 3 }][view[0]].value);
  throw 1;
}
console.log(view[0]);

export function read(): number {
  return view[0];
}
