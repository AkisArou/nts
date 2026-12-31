// expect: NTS1001 a value of type `any` given to a library method
//
// The provider tells its parameter's arms apart by the types they declare; an
// `any` can be a number, which is none of them.
export function subject(value: number): number {
  const like: any = value;
  return Temporal.PlainTime.from(like).hour;
}

export function control(value: number): number {
  const like: string | Temporal.PlainTime = value > 12 ? "11:00" : new Temporal.PlainTime(value);
  return Temporal.PlainTime.from(like).hour;
}
