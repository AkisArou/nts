// run: build
//
// A method of `A` read through an instance of its subclass `B` and called
// with another receiver: `b.via.call(a, b)`. The bound-method closure's
// receiver field is declared as `A` and read back as `A`, while the frame
// allocated for it is laid out with the field typed as `B`, the class of the
// one value stored. C refuses the program: "assignment to 'NtsObj_A *' from
// incompatible pointer type 'NtsObj_B *'". LLVM and the JVM print node's
// answer, `tag B`. Found by the coordinator's read of #1849's private names
// (main 5dbc63609b09 gives the same). The control,
// a-method-read-through-a-subclass-instance-and-called-on-another-object-control,
// differs only in reading the method through an instance of `A`, and agrees.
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
observe("tag", b.via.call(a, b));
done();
