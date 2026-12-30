// expect: a property `weakResource` of unrepresentable type (a union of `WeakRef` | null)
//
// EventTarget in runtime/web-platform/src/core/events.ts stores the optional
// resource in a listener record. Compare the same record read with a strong
// nullable reference, which already has storage.
class Resource {
  label = "live";
}

interface ListenerRecord {
  weakResource: WeakRef<Resource> | null;
}

export function read(record: ListenerRecord): string {
  return record.weakResource?.deref()?.label ?? "missing";
}

export function readStrong(record: { weakResource: Resource | null }): string {
  return record.weakResource?.label ?? "missing";
}
