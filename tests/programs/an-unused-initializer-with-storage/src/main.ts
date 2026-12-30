// The unused call still evaluates its initializer. The matching refusal
// fixture uses a constructor whose result has no representation.
var unused = Boolean(true);
console.log(42);
