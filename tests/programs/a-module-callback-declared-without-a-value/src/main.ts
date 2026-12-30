let callback: (n: number) => number;
var action: () => void;
let argumentCalls = 0;

function argument(): number {
  argumentCalls += 1;
  return 3;
}

function read(): string {
  return typeof callback;
}

function call(): number {
  return callback(argument());
}

function optionalCall(): number | undefined {
  return callback?.(argument());
}

function installAddition(offset: number): void {
  callback = n => n + offset;
}

function installMultiplication(): void {
  callback = n => 2 * n;
}

function runAction(): void {
  action();
}

function noResult(): void {}
const direct = noResult;
function initialized(n: number): number { return n + 4; }
const initializedCallback = initialized;

const before = read();
const optionalBefore = optionalCall();
let caught = "";
try {
  call();
} catch (error) {
  if (error instanceof TypeError) caught = error.message;
}

const afterFailure = argumentCalls;
installAddition(6);
const added = call();
installMultiplication();
const multiplied = optionalCall();

let missingAction = false;
try {
  runAction();
} catch (error) {
  missingAction = error instanceof TypeError;
}
action = noResult;
runAction();
direct();
console.log(
  "out", before, optionalBefore, caught, afterFailure, read(),
  added, multiplied, argumentCalls, missingAction, initializedCallback(3)
);
