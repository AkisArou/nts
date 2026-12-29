// Backend primitives only. ECMAScript balancing, clipping, disambiguation and
// option/error behavior belong to shared algorithms, not these adapters.
import type { TimeZoneRules } from "./zone-rules.ts";

export type { TimeZoneRules } from "./zone-rules.ts";
export { localTime, utcTime } from "./zone-rules.ts";

export type TimeDisambiguation = "compatible" | "earlier" | "later" | "reject";

export interface TimeHost {
  nowMilliseconds(): number;
  defaultTimeZone(): TimeZoneRules;
}

export class FixedTimeZone {
  readonly id: string;
  readonly primaryId: string;
  readonly offset: number;
  constructor(id: string, offsetMilliseconds: number, primaryId: string = id) {
    this.id = id;
    this.primaryId = primaryId;
    this.offset = offsetMilliseconds;
  }
  offsetMilliseconds(_epochMilliseconds: number): number {
    return this.offset;
  }
  localOffsetMilliseconds(_localMilliseconds: number, _former: boolean): number {
    return this.offset;
  }
  transition(_epochMilliseconds: number, _forward: boolean): number | null {
    return null;
  }
}

export const UTC = new FixedTimeZone("UTC", 0);

export function disambiguate(
  localMilliseconds: number,
  zone: TimeZoneRules,
  choice: TimeDisambiguation,
): number {
  const former = zone.localOffsetMilliseconds(localMilliseconds, true);
  const latter = zone.localOffsetMilliseconds(localMilliseconds, false);
  if (former === latter) return localMilliseconds - former;
  if (choice === "reject") throw new RangeError("Ambiguous local time");
  const first = localMilliseconds - Math.max(former, latter);
  const last = localMilliseconds - Math.min(former, latter);
  if (choice === "earlier") return first;
  if (choice === "later") return last;
  // Increasing offset is a gap: move forward. Decreasing offset is an overlap:
  // choose its first occurrence. This also handles transitions below one hour.
  return former < latter ? last : first;
}
