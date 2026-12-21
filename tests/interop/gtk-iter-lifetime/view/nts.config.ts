// The control for ../views: a stream read through one view (see src/main.ts).
// Its own project, so each program runs one `main`.
import { defineConfig, app } from "@nts/config";

export default defineConfig({
  products: {
    view: app.gtk({ entry: "./src/main.ts", backend: "c" }),
    "view-llvm": app.gtk({ entry: "./src/main.ts", backend: "llvm" }),
  },
  dependencies: {
    "linux-gnu": { from: "pkg-config", packages: ["gtk4"] },
  },
});
