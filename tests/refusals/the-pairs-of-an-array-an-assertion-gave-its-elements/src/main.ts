// expect: a `for...of` over the `[index, element]` pairs of an array a type predicate claims to know the elements of
//
// `values` is declared `unknown`, and the assertion says `number[]` of an array
// that holds a string. The pair would hold the string's slot read as a number.
//
// The control walks an array declared with its elements' type.

function assertNumbers(value: unknown): asserts value is number[] {}

export function claimed(): string {
  const values: unknown = [2, "7"];
  assertNumbers(values);
  let text = "";
  for (const entry of values.entries()) {
    text += `${entry[0]}:${typeof entry[1]} `;
  }
  return text;
}

export function control(): string {
  const values: number[] = [2, 7];
  let text = "";
  for (const entry of values.entries()) {
    text += `${entry[0]}:${typeof entry[1]} `;
  }
  return text;
}
