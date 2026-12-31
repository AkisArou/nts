// expect: NTS1001 `addedByTheProgram`, which `PlainTime` does not declare
//
// The declaration adds a member that nothing assigns. The class nts supplies
// has no such member, and the read says so.
declare global {
  namespace Temporal {
    interface PlainTime {
      readonly addedByTheProgram: number;
    }
  }
}

export function subject(): number {
  return new Temporal.PlainTime(1).addedByTheProgram;
}

export function control(): number {
  return new Temporal.PlainTime(1).hour;
}
