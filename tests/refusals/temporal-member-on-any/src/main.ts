// expect: NTS1001 `hour` on `any`, which is erased here
export function subject(): number {
  const time: any = new Temporal.PlainTime(5);
  return time.hour;
}

export function control(): number {
  const time: any = new Temporal.PlainTime(5);
  return time instanceof Temporal.PlainTime ? time.hour : -1;
}
