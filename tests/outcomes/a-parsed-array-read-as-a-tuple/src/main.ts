// A tuple has a layout of its own, and an array of the untyped `JSON.parse` tree
// does not: read as one, the array's storage was read as the tuple's fields. The
// cast stops the program by name.
//
// The controls read a tuple the program made, and the array as the array it is.
interface Open {
  payload: unknown;
}
const made: unknown = [1, "b"] satisfies [number, string];
const [one, letter] = made as [number, string];
observe("1 b", one + " " + letter);
const TEXT = '{"payload":[1,"b"]}';
const message: Open = JSON.parse(TEXT);
const array = message.payload as unknown[];
observe("2 1", array.length + " " + String(array[0]));
const [count, label] = message.payload as [number, string];
observe("1 b", count + " " + label);
done();
