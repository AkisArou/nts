// A getter that throws, reached by Object.entries enumerating its object
// inside a `try`: a guard. The throw used to escape the handler and end the
// program ("uncaught RangeError: from the getter"), where node catches it,
// because the raising analysis asked only an access that names a member which
// accessors it runs. Found by test262's
// built-ins/Object/{entries,values}/exception-during-enumeration.js.
// programs/a-throwing-getter-read-without-its-name holds the other reads that
// name no member. The control -- the same object with a quiet getter -- is
// outcomes/object-entries-of-an-object-with-a-getter.
const trapped = {
  get a(): number {
    throw new RangeError("from the getter");
  },
};
let seen = "none";
try {
  Object.entries(trapped);
} catch (e) {
  seen = e instanceof RangeError ? "RangeError" : "another error";
}
observe("entries of a throwing getter", seen);
done();
