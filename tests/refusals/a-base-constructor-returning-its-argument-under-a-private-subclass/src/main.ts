// expect: NTS1001 a constructor returning an object, which replaces the instance `new` would have answered
//
// A base constructor that returns its argument makes that object the result
// of `super()`, and a subclass's private fields are then defined on it: node
// answers `#mark in target` true for the plain object passed in. The brand
// checks this compiler makes test an object's class, which that object does
// not have, so the constructor stays refused rather than answering a wrong
// `TypeError` (#1849).
class Base {
  constructor(target: object) {
    return target as Base;
  }
}
class Marked extends Base {
  #mark = 1;
  static marks(value: object): boolean {
    return #mark in value;
  }
}
const target = {};
new Marked(target);
if (!Marked.marks(target)) throw new Error("the returned object carries no brand");
