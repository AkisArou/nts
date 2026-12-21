// A stream read through a view of a view, made in a loop (see src/main.ts).
// Its own project, so each program runs one `main`.
import { defineConfig, app } from "@nts/config";

export default defineConfig({
  products: {
    views: app.gtk({ entry: "./src/main.ts", backend: "c" }),
    "views-llvm": app.gtk({ entry: "./src/main.ts", backend: "llvm" }),
  },
  dependencies: {
    "linux-gnu": { from: "pkg-config", packages: ["gtk4"] },
  },
});
