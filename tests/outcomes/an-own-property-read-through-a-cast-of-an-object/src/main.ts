// The cast field read from this React-derived probe now agrees with node;
// tests/programs/an-own-property-read-through-a-cast-keeps-its-value guards it.
// The remaining gap is a cast to an index signature of an object a literal
// wrote: a dictionary is a table here and the literal is a layout, so the cast
// stops by name. It once passed the object on as a table, and `Object.hasOwn`
// read its fields as one: false, or a fault, as they happened to fall. Node
// answers true. `in` on the same object agrees, and a property read through a
// concrete typed binding is the control.
function hasOwn(object: { readonly [key: string]: unknown }, key: string): boolean {
  return Object.hasOwn(object, key);
}

function probe(value: object): string {
  const has = "$$typeof" in value;
  const own = hasOwn(value as { readonly [key: string]: unknown }, "$$typeof");
  return String(has) + " " + String(own);
}

const typed: { $$typeof?: unknown } = { $$typeof: 7 };
observe("in, hasOwn through a cast", probe({ $$typeof: 7 }));
observe("read from a typed binding (control)", String(typed.$$typeof));
done();
