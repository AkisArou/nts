// A class that implements an interface with a field and is never made is
// still an owner of the field's accessor family: the family's contract is a
// row at every owner. `Unmade` keeps `value` at another position than
// `First`, so the family dispatches. The control makes an `Unmade`.
interface Counter {
  value: number;
}

class First implements Counter {
  value = 1;
  other = 10;
}

class Last implements Counter {
  other = 20;
  value = 2;
}

class Unmade implements Counter {
  other = 30;
  more = 40;
  value = 3;
}

function read(counter: Counter): number {
  return counter.value;
}

const counters: Counter[] = [new First(), new Last()];
let total = 0;
for (const counter of counters) total += read(counter);
console.log(total);
console.log(typeof Unmade);
