// The control of `a-signature-row-nothing-makes-as-itself`: the closures are
// called directly, through no signature.
const one = () => 1;
const fails = (): number => {
  throw new Error("no");
};

function attemptOne(): number {
  try {
    return one();
  } catch {
    return -1;
  }
}

function attemptFails(): number {
  try {
    return fails();
  } catch {
    return -1;
  }
}

console.log(attemptOne());
console.log(attemptFails());
