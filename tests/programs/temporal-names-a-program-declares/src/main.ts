// A program's own types keep their meaning beside the library's of the same
// name, and members it adds to a library interface change nothing else.
interface OverflowOptions {
  overflow: number;
}

declare global {
  namespace Temporal {
    interface PlainTime {
      readonly addedByTheProgram?: number;
    }
  }
}

function doubled(options: OverflowOptions): number {
  return options.overflow * 2;
}

export function itsOwnOptions(n: number): string {
  const options: Temporal.OverflowOptions = { overflow: "constrain" };
  const time = Temporal.PlainTime.from({ hour: 30 }, options);
  return `${doubled({ overflow: n })} ${time.hour}`;
}

export function anAugmentedInterface(n: number): number {
  return new Temporal.PlainTime(Number.isFinite(n) ? Math.abs(Math.trunc(n)) % 24 : 0).hour;
}
