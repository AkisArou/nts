// The control of `a-family-owner-nothing-makes`: an `Unmade` is made.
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

const counters: Counter[] = [new First(), new Last(), new Unmade()];
let total = 0;
for (const counter of counters) total += read(counter);
console.log(total);
console.log(typeof Unmade);
