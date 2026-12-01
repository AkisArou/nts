type Budget = { slots: number; fe: number };
type Step = { slots: number; min?: number; fe?: boolean };

// Elastic grants can return slots; a fixed grant only ends with its step.
// Withholding cannot help a candidate that exceeds the remaining fixed floor:
// the slots and frontends fixed steps hold.
export function fixedReservation(step: Step, fixed: Budget, budget: Budget): number {
  const least = Math.min(step.min ?? Math.max(1, Math.ceil(step.slots / 2)), step.slots, budget.slots);
  if (fixed.slots + least > budget.slots || fixed.fe + (step.fe ? least : 0) > budget.fe) return 0;
  return least;
}
