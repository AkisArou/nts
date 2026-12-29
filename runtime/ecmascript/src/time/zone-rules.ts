export interface TimeZoneRules {
  // A pinned rule snapshot, stable for the lifetime of this value.
  readonly id: string;
  offsetMilliseconds(epochMilliseconds: number): number;
  // Former and latter offsets describe the two sides of a discontinuity.
  localOffsetMilliseconds(localMilliseconds: number, former: boolean): number;
  transition(epochMilliseconds: number, forward: boolean): number | null;
}

export function localTime(epochMilliseconds: number, zone: TimeZoneRules): number {
  return epochMilliseconds + zone.offsetMilliseconds(epochMilliseconds);
}

export function utcTime(localMilliseconds: number, zone: TimeZoneRules): number {
  if (!Number.isFinite(localMilliseconds)) return NaN;
  return localMilliseconds - zone.localOffsetMilliseconds(localMilliseconds, true);
}
