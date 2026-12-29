// Types for step-table.mjs, for the TypeScript that reads the gate's step
// table; the fields are the ones its header comment defines.
export type StepRow = {
  name: string;
  slots: number;
  min?: number;
  elastic?: boolean;
  fe?: boolean;
  nts?: boolean;
  needs?: readonly string[];
  after?: readonly string[];
  lock?: string;
  host?: string;
  favoured?: boolean;
  treeOnly?: boolean;
  wide?: boolean;
  capabilities?: readonly string[];
  bound?: number;
  ownTemporary?: true;
  buildsIn?: "target";
  doc: string;
};
export const STEPS: readonly StepRow[];
export const WIDE: ReadonlySet<string>;
export function stepPrerequisites(step: Readonly<Pick<StepRow, "needs" | "nts">> | undefined): readonly string[];
/** What is wrong with the table, or null. */
export function stepTableProblem(steps?: readonly StepRow[]): string | null;
