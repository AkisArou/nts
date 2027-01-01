// **Stops by name, where it crashed.** `texts` is a `string[]` name of an empty
// array, and `fill` puts a number in it under another name. Nothing was wrong
// when `texts` was made, so that is not where it can be told: C and LLVM then read
// the number as a pointer, and the JVM threw a `ClassCastException` (#1961). A name
// of an array with no kind yet is asked again where something may have filled it.
//
//     an array read as `string[]` whose elements are not held as strings
//
// What lifts it is a reader that asks each element what it is.
//
// The control fills it as the name says. An empty array no such name reads again is
// tests/programs/an-empty-array-looked-at-keeps-no-kind.
class Bag {
  items: any = [];
}

function fill(bag: Bag, asText: boolean): void {
  if (asText) (bag.items as string[]).push("k");
  else (bag.items as number[]).push(1);
}

function first(texts: string[]): string {
  return `${texts.length} ${texts[0]}`;
}

function kept(bag: Bag, asText: boolean): string {
  const texts = bag.items as string[];
  const before = texts.length;
  fill(bag, asText);
  return `${before} ${first(texts)}`;
}

observe("as its name says", kept(new Bag(), true));
observe("as another", kept(new Bag(), false));
done();
