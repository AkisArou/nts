// expect: NTS1001 a top-level `await` is not supported by this lowering yet
// Control: remove `await`. The default expression still runs before the print.
function value(): number {
    console.log(41);
    return 7;
}

export default await value();
console.log(42);
