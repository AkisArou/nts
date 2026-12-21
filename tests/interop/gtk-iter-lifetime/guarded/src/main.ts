// `lifetime` (../../src/main.ts) with one difference: a string is built
// before the buffer is made. Building a string guards its length, and a
// function's guards throw from one shared block made at the first of them, so
// the buffer is made after an exit it reaches and does not dominate. The
// buffer must still be held until the function returns: nothing names it in
// that exit, so its release belongs on the edges into it. Refusing that hold
// released the buffer at its last read, `get_text`, before the iterators into
// it were read (#1711). `lifetime`, whose only string is built after the
// buffer, is the control.
import { GtkTextBuffer, GtkTextIter } from "c:Gtk-4.0";
import { g_ascii_strdown } from "c:GLib-2.0";

function main(): void {
  // Text C answers, of a length only the run knows, so its length is guarded.
  const label = "guarded " + g_ascii_strdown("Seven", -1);
  const buffer = new GtkTextBuffer({});
  buffer.set_text("hello world", -1);
  const start = new GtkTextIter();
  const end = new GtkTextIter();
  buffer.get_bounds(start, end);
  const all = buffer.get_text(start, end, false);
  start.forward_chars(6);
  console.log(label + " " + all + " " + String(start.get_offset()) + " " + String(end.get_offset()));
}

main();
