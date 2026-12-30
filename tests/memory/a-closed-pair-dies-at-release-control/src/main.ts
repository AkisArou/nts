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
  const last = new Link(value + 2);
  child.child = last;
  last.child = parent;
  child.parent = null;
  child.kept = note;
  return parent;
}

export function work(n: number): number {
  const note = new Note(n + 50);
  const slots = [pair(n, note), pair(n + 10, note)];
  const first = slots[0].child!.value;
  slots[0] = pair(n + 20, note);
  return first + slots[1].child!.child!.child!.value + note.value;
}
