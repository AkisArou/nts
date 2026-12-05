// A GTK4 executable whose loop is GLib: `app.gtk` builds for `target.gtk()`,
// whose profile pins `host:loop` to GLib's; GTK itself arrives through pkg-config.
import { defineConfig, app, sources } from "@nts/config";

export default defineConfig({
  products: {
    loop: app.gtk({ entry: "./src/main.ts", backend: "c" }),
  },
  native: [sources({ dir: "native" })],
  dependencies: {
    "linux-gnu": { from: "pkg-config", packages: ["gtk4"] },
  },
});
