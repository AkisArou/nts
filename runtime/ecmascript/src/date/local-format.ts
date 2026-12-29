import { localTime } from "../time/zone-rules.ts";
import type { TimeZoneRules } from "../time/zone-rules.ts";
import { dateFromTime, yearFromTime } from "./calendar.ts";
import { clockString, displayYear, monthName, pad, weekdayName } from "./format.ts";

export function formatDate(time: number, zone: TimeZoneRules): string {
  if (!Number.isFinite(time)) return "Invalid Date";
  const local = localTime(time, zone);
  return (
    weekdayName(local) +
    " " +
    monthName(local) +
    " " +
    pad(dateFromTime(local), 2) +
    " " +
    displayYear(yearFromTime(local))
  );
}

export function formatTime(time: number, zone: TimeZoneRules): string {
  if (!Number.isFinite(time)) return "Invalid Date";
  const local = localTime(time, zone);
  const offset = zone.offsetMilliseconds(time);
  const minutes = Math.floor(Math.abs(offset) / 60000);
  return (
    clockString(local) +
    " GMT" +
    (offset < 0 ? "-" : "+") +
    pad(Math.floor(minutes / 60), 2) +
    pad(minutes % 60, 2)
  );
}

export function formatLocal(time: number, zone: TimeZoneRules): string {
  return Number.isFinite(time)
    ? formatDate(time, zone) + " " + formatTime(time, zone)
    : "Invalid Date";
}
