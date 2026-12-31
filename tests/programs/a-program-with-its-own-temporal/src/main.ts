// The program's `Temporal` is not the library's: nothing of a provider is
// selected or linked for it.
namespace Temporal {
  export class PlainTime {
    readonly hour: number;

    constructor(hour: number) {
      this.hour = hour;
    }

    toString(): string {
      return `own ${this.hour}`;
    }
  }
}

export function itsOwnClass(n: number): string {
  const time = new Temporal.PlainTime(n);
  return `${time.toString()} ${time instanceof Temporal.PlainTime}`;
}
