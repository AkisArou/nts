// A write by a key its type does not list would add a property, which an object
// of a fixed layout has no room for: the program stops by name, and no other
// field changes.
const table: Record<"a" | "b", number> = { a: 1, b: 2 };
const asked: string[] = ["a", "q"];
for (const key of asked as ("a" | "b")[]) table[key] = 5;
observe("5 2", `${table.a} ${table.b}`);
done();
