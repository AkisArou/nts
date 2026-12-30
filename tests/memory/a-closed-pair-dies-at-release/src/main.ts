class Link {
  parent: Link | null = null;
  child: Link | null = null;
  kept: Note | null = null;
  value: number;
  constructor(value: number) { this.value = value; }
}

class Note {
  value: number;
  constructor(value: number) { this.value = value; }
}

function pair(value: number, note: Note): Link {
  const parent = new Link(value);
  const child = new Link(value + 1);
  parent.child = child;
  child.parent = parent;
  child.kept = note;
  return parent;
}

export function work(n: number): number {
  const note = new Note(n + 50);
  const slots = [pair(n, note), pair(n + 10, note)];
  const first = slots[0].child!.value;
  slots[0] = pair(n + 20, note);
  // Dropping the array also finds two pairs while destruction is in progress.
  return first + slots[1].child!.parent!.value + note.value;
}
