// The gauges are exported, so a receiver read from them is open: it may not be
// one of this program's allocations. It is still an object of a compiled
// class, so the call runs one of the program's rows and its outcome is sealed.
class Reading {
  value: number;
  constructor(value: number) {
    this.value = value;
  }
}

class Gauge {
  measure(reading: Reading): number {
    return reading.value + 1;
  }
}

class DoublingGauge extends Gauge {
  override measure(reading: Reading): number {
    return reading.value * 2;
  }
}

export const gauges: Gauge[] = [new Gauge(), new DoublingGauge()];

export function work(start: number): number {
  let total = 0;
  for (let i = 0; i < 4; i++) {
    const reading = new Reading(start + i);
    total += gauges[i & 1].measure(reading);
  }
  return total;
}
