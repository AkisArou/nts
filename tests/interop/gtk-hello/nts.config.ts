// A GTK4 executable. `app.gtk` builds for `target.gtk()`, whose profile runs
// GLib's main loop; GTK itself arrives through pkg-config.
import { defineConfig, app, sources } from "@nts/config";

export default defineConfig({
  products: {
    hello: app.gtk({ entry: "./src/main.ts", backend: "c" }),
  },
  native: [sources({ dir: "native" })],
  dependencies: {
    "linux-gnu": { from: "pkg-config", packages: ["gtk4"] },
  },
});
