// A stream made in a loop is released at its last read: one value stands for
// every iteration's stream, so nothing holds it to the function's end. Its
// last read must be the read through it. `g_memory_input_stream_new_from_bytes`
// answers a `GInputStream *` the binding views as the `GMemoryInputStream` it
// is, and `g_input_stream_read` takes it as a `GInputStream *` again: the read
// names the stream only through a view of a view, after the branch that lends
// the buffer. Following one step of that chain left the stream dead at the
// read, and it was unreferenced before it (#1711). `view` (../view) is the
// control: the same stream over the same bytes, read with no view.
import { g_input_stream_read, g_memory_input_stream_new_from_bytes } from "c:Gio-2.0";
import { g_bytes_new, g_bytes_unref } from "c:GLib-2.0";

function main(): void {
  const read: string[] = [];
  for (let round = 0; round < 2; round++) {
    const bytes = g_bytes_new(new Uint8Array([104, 105 + round]));
    const stream = g_memory_input_stream_new_from_bytes(bytes);
    g_bytes_unref(bytes); // the stream holds its own reference
    const buffer = new Uint8Array(4);
    const count = g_input_stream_read(stream, buffer, null);
    read.push(String(count) + ":" + String(buffer[0]) + "," + String(buffer[1]));
  }
  console.log("views " + read.join(" "));
}

main();
