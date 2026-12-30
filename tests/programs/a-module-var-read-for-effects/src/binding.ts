export var aliased: number;

// The importing reader needs the flag even though this read discards the value.
// @ts-expect-error -- deliberate read before the assignment.
void aliased;

export function storeAlias(value: number): void {
  aliased = value;
}
