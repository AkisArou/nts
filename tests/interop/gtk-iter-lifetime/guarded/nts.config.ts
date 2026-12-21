// The lifetime arm with a string built before the buffer (see src/main.ts).
// Its own project, so each program runs one `main`.
import { defineConfig, app } from "@nts/config";

export default defineConfig({
  products: {
    guarded: app.gtk({ entry: "./src/main.ts", backend: "c" }),
    "guarded-llvm": app.gtk({ entry: "./src/main.ts", backend: "llvm" }),
  },
  dependencies: {
    "linux-gnu": { from: "pkg-config", packages: ["gtk4"] },
  },
});
