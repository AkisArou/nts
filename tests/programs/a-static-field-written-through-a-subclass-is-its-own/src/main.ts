// A static field a subclass does not declare is the base's until it is written
// through the subclass. The write makes the subclass a property of its own, and
// the base's stays as it was.

class Counter {
  static count = 0;
  static total = 100;
  static bump(): number {
    this.count++;
    return this.count;
  }
  static add(by: number): void {
    this.total += by;
  }
  static setBoth(count: number, total: number): void {
    [this.count, this.total] = [count, total];
  }
}
class Clicks extends Counter {}
class Doubles extends Clicks {}

export function increments(n: number): string {
  Counter.count = 0;
  const seen: number[] = [];
  for (let i = 0; i <= (n & 3); i++) seen.push(Clicks.bump());
  seen.push(Counter.count, Clicks.count, Doubles.count);
  Counter.bump();
  seen.push(Counter.count, Clicks.count, Doubles.count);
  Doubles.bump();
  seen.push(Counter.count, Clicks.count, Doubles.count);
  return seen.join();
}

export function compound(n: number): string {
  Counter.total = 100;
  Doubles.add(n);
  return Counter.total + "," + Clicks.total + "," + Doubles.total;
}

export function destructured(n: number): string {
  Counter.setBoth(1, 2);
  Clicks.setBoth(n, 7);
  return Counter.count + "," + Counter.total + "," + Clicks.count + "," + Clicks.total;
}

class Settings {
  static size = 1;
  static get(): number {
    return this.size;
  }
}
class Page extends Settings {
  // A store through `super` is a store on the receiver.
  static put(size: number): void {
    super.size = size;
  }
  static sum(): number {
    return super.size + this.size;
  }
}
class Wide extends Page {}

export function throughSuper(n: number): string {
  Page.put(n);
  const first = Settings.get() + "," + Page.get() + "," + Page.sum();
  Wide.put(n + 5);
  return first + "|" + Settings.get() + "," + Page.get() + "," + Wide.get() + "," + Wide.sum();
}

class Level {
  static of = 1;
  static scale = 1;
  static get scaled(): number {
    return this.scale * 10;
  }
  static set scaled(to: number) {
    this.scale = to;
  }
}
class High extends Level {}

export function throughASetter(n: number): string {
  Level.scaled = 1;
  High.scaled = n;
  return Level.scaled + "," + High.scaled + "," + Level.scale + "," + High.scale;
}

// Before a subclass's own definition runs, the name is still the base's.
class Early extends Settings {
  static first = Early.get();
  static override size = 5;
  static second = this.get();
  static third = 0;
  static {
    this.third = this.get() + 10;
  }
}

export function beforeItsDefinition(): string {
  return Early.first + "," + Early.second + "," + Early.third;
}
