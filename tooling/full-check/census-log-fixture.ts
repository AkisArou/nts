import type {TestContext} from "node:test";
import {recordedCensusLog} from "../census/recorded-log.ts";

export function censusReport(rows: string[], kind = "REGRESSED"): string {
  return [
    "  census start: fixture", "  pass-count: 1", "  negatives-accepted: 0",
    "  against results/fixture.tsv:",
    ...["REGRESSED", "CHANGED", "MISSING"].flatMap(category => [
      `         ${category === kind ? rows.length : 0}  ${category}`,
      ...(category === kind ? rows.map(row => `              ${row}`) : []),
    ]),
    "  NOT RECONCILED: the recorded outcomes changed; see above, then re-record with --record if intended",
  ].join("\n");
}

export function recordedCensus(_t: TestContext, raw: string, exit: 0 | 1 = 1) {
  const {lines,status}=recordedCensusLog(raw,exit);
  return {stdout:lines.join("\n")+"\n",stderr:"",status};
}
