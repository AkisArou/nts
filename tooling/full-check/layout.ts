// Persistent service paths, shared with disk upkeep without importing service state.
import {homedir} from 'node:os';
import {join} from 'node:path';

export const DISK_CENSUS_UNIT='nts-full-check-disk-census';
export const MEASUREMENT_UNIT='nts-full-check-gate';

export type Layout = {
  /** ~/.cache/nts-full-check: everything the full check owns. */
  home: string;
  /** The gate tree pinned.sh checks each measured commit out in. */
  tree: string;
  /** Its cargo target. */
  target: string;
  /** The installed entry and supervisor, updated from verified. */
  controller: string;
  /** The selected controller child, at main or the verified fallback. */
  controllerRun: string;
  /** Shared by the count and legacy gate workers, exclusive during a controller checkout. */
  controllerLock: string;
  controllerReceipt: string;
  /** A measurement reads its controller sources here until its unit is gone. */
  measurementCode: string;
  /**
   * Each part's records tree: its records unit records there at the run's
   * commit, and the controller applies their delta there on main. Each builds
   * what it builds in its own `target/`.
   */
  records: Readonly<Record<'core'|'wide', string>>;
  /**
   * The nightly benchmarks' tree: the benchmarks unit measures there at
   * verified, and the controller publishes the run's record there on main.
   */
  bench: string;
  /** The bench tree's exclusive target, expected to hold 15–40 GiB of release artifacts. */
  benchTarget: string;
  runs: string;
  state: string;
  /** The full count after maintenance. */
  count: string;
  /** The independent hourly survey's result and maintenance progress. */
  lightCount: string;
  countMaintenance: string;
  countSweep: string;
  /** Each hourly upkeep owner's last log and outcome (upkeep.ts). */
  upkeep: string;
  /** Durable receipts for the sweep's issue scratch removals. */
  issueScratchReceipts: string;
  /** The cited folders' build output a count announced, before a later count's sweep prunes it. */
  issueScratchAnnounced: string;
  /** Latest daily holder sizes, published atomically for the hourly count. */
  diskCensus: string;
  /** The hourly count's index of the pins open issues' scratch cites (agent-pins.ts). */
  pinCitations: string;
  /**
   * The native-count snapshots, one directory per accepted revision
   * (counts.ts): what the `native-counts` step compares each new main with.
   */
  counts: string;
  lock: string;
  /** An operator's request to recompose a refused culprit revert, until the controller takes it. */
  recompose: string;
};

export function layout(cache = join(homedir(), ".cache")): Layout {
  const home = join(cache, "nts-full-check");
  return {
    home,
    tree: join(home, "tree"),
    target: join(home, "target"),
    controller: join(home, "controller"),
    controllerRun: join(home, "controller-run"),
    controllerLock: join(home, "controller.lock"),
    controllerReceipt: join(home, "controller-selection.json"),
    measurementCode: join(home, "measurement-code"),
    records: { core: join(home, "records", "core"), wide: join(home, "records", "wide") },
    bench: join(home, "bench"),
    benchTarget: join(home, "bench-target"),
    runs: join(home, "runs"),
    state: join(home, "state-v2.json"),
    count: join(home, "count.json"),
    lightCount: join(home, "count-survey.json"),
    countMaintenance: join(home, "count-maintenance.json"),
    countSweep: join(home, "count-sweep.json"),
    upkeep: join(home, "upkeep"),
    issueScratchReceipts: join(home, "issue-scratch-receipts"),
    issueScratchAnnounced: join(home, "issue-scratch-announced"),
    diskCensus: join(home, "disk-census.json"),
    pinCitations: join(home, "pin-citations.json"),
    counts: join(home, "counts"),
    lock: join(home, "service.lock"),
    recompose: join(home, "recompose-revert.json"),
  };
}

