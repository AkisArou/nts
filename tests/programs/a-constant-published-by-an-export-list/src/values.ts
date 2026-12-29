const COUNT = 42;
const DOUBLE = COUNT * 2;
const READY = true;
const ABSENT = null;

function bump(n: number): number {
  return n + COUNT;
}

export { ABSENT, bump, COUNT, DOUBLE, READY };
