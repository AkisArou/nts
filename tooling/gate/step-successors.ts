// A removed step's checks and the steps that now run them: how much work the
// gate expects a successor to bring before it has history of its own (run.mjs,
// step-scheduling.ts).
export const STEP_SUCCESSORS: Record<string, { steps: string[] }> = {
  // One step per backend, each against its own record.
  "typescript-cases": { steps: ["typescript-c", "typescript-llvm", "typescript-jvm"] },
};
