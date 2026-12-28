// The control: the same gauges, unpublished, so every receiver is one of
// the program's own allocations.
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

const gauges: Gauge[] = [new Gauge(), new DoublingGauge()];

export function work(start: number): number {
  let total = 0;
  for (let i = 0; i < 4; i++) {
    const reading = new Reading(start + i);
    total += gauges[i & 1].measure(reading);
  }
  return total;
}
