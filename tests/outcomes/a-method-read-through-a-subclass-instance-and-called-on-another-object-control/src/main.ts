// run: build
//
// The control for a-method-read-through-a-subclass-instance-and-called-on-
// another-object: the same call, with the method read through an instance of
// `A` rather than of its subclass. Every backend prints node's `tag B`.
class A {
  tag = "A";
  via(o: A): string {
    return o.tag;
  }
}
class B extends A {
  extra = 1;
}
const a = new A();
const b = new B();
b.tag = "B";
observe("tag", a.via.call(a, b));
done();
