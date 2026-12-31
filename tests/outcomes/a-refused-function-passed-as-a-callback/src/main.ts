// **A refused function passed as a callback stops by name if it is called.**
//
// `Object.setPrototypeOf` is a permanent boundary, so `detach` is refused. Each
// statement that passed it used to be skipped, so the lines a program printed
// without calling it were missing too, and it ended as if nothing had happened.
//
// The control is each call before the last: the same function is passed, and
// nothing calls it.
type Named = (tag: string) => string;

function detach(tag: string): string {
  return tag + String(Object.setPrototypeOf({}, null) === null);
}
function choose(wanted: boolean, make: Named): string {
  return wanted ? make("x") : "not called";
}
class Holder {
  readonly make: Named;
  constructor(make: Named) {
    this.make = make;
  }
  choose(wanted: boolean): string {
    return choose(wanted, this.make);
  }
}

observe("named", choose(false, detach));
observe("arrow", choose(false, (tag) => detach(tag)));
const held = new Holder(detach);
observe("held", held.choose(false));
observe("refused", held.choose(true));
done();
