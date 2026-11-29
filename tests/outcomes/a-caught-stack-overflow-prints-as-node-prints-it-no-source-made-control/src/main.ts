// run: check
//
// The control of a-caught-stack-overflow-prints-as-node-prints-it-no-source-made: the same program with a RangeError made in the
// source, the one difference, so lowering laid the class out before #885 too.
let caught: unknown = null;

function deeper(n: number): number {
  try {
    return deeper(n + 1);
  } catch (e) {
    if (caught === null) caught = e;
    return 0;
  }
}

deeper(0);
console.log(`${caught}`);
console.log(String(caught));
console.log("" + caught);
console.log(typeof caught);
console.log(caught instanceof Error ? caught.name + ": " + caught.message : "not an Error");
console.log(caught instanceof TypeError, caught instanceof RangeError);
const error = caught as Error;
console.log(error.name + " " + error.message.length + " " + (error.cause === undefined));
const made: unknown = new RangeError("control");
console.log(made instanceof RangeError);
