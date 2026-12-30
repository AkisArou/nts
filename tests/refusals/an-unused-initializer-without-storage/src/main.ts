// expect: NTS1001 a `new` of unrepresentable type (`Function`) is not supported by this lowering yet
// The unused binding must still evaluate its initializer. The next statement
// has its own effect and must survive the named cut.
var unused = new Function('');
console.log(42);
