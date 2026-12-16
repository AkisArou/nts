// A call through a function signature: the signature's own class is a face
// no allocation names, and its row holds the declaration the call's ABI and
// the JVM's interface member come from. It is kept as declared, not when
// something makes it. The control calls the same closures directly.
function attempt(f: () => number): number {
  try {
    return f();
  } catch {
    return -1;
  }
}

console.log(attempt(() => 1));
console.log(
  attempt(() => {
    throw new Error("no");
  }),
);
