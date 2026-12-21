// The control for `views` (../views): the same loop, the same stream over the
// same bytes, read through the caller's lent buffer after the branch that
// lends it, with one difference, the view chain. GBytesIcon's load is
// `g_memory_input_stream_new_from_bytes` on the icon's bytes, and its binding
// answers the `GInputStream *` with no constructor view, so the read names the
// stream directly. This passed before #1711's fix as after, and prints the
// same reads as `views`. (`instanceof` narrows the `GIcon` the constructor
// answers to the `GLoadableIcon` it is; those views are the icon's.)
import { GBytesIcon, g_bytes_icon_new, g_input_stream_read, g_loadable_icon_load } from "c:Gio-2.0";
import { g_bytes_new, g_bytes_unref } from "c:GLib-2.0";

function main(): void {
  const read: string[] = [];
  for (let round = 0; round < 2; round++) {
    const bytes = g_bytes_new(new Uint8Array([104, 105 + round]));
    const icon = g_bytes_icon_new(bytes);
    g_bytes_unref(bytes); // the icon holds its own reference
    if (!(icon instanceof GBytesIcon)) throw new Error("g_bytes_icon_new answered no GBytesIcon");
    const stream = g_loadable_icon_load(icon, 0, null, null);
    const buffer = new Uint8Array(4);
    const count = g_input_stream_read(stream, buffer, null);
    read.push(String(count) + ":" + String(buffer[0]) + "," + String(buffer[1]));
  }
  console.log("view " + read.join(" "));
}

main();
