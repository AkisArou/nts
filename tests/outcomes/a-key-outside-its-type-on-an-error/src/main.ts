// An error held at an interface has a `stack`, which a compiled error does not
// keep.
interface Named {
  name: string;
  message: string;
}
function missing(named: Named, key: string): boolean {
  return named[key as keyof Named] === undefined;
}
observe("false", String(missing(new Error("m"), "message")));
observe("false", String(missing(new Error("m"), "stack")));
done();
