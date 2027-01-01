// A `(number | undefined)[]` holds tagged values and a `number[]` holds numbers,
// so one read as the other summed its tags. The cast stops the program by name.
//
// The control reads the elements through the type the text was parsed as.
const values: (number | undefined)[] = JSON.parse("[2,3]");
observe("5", String((values[0] ?? 0) + (values[1] ?? 0)));
const numbers = values as unknown as number[];
observe("5", String(numbers[0] + numbers[1]));
done();
