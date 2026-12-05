// A GtkTextBuffer whose last use comes before its iterators' (see src/main.ts).
import { defineConfig, app } from "@nts/config";

export default defineConfig({
  products: {
    lifetime: app.gtk({ entry: "./src/main.ts", backend: "c" }),
    "lifetime-llvm": app.gtk({ entry: "./src/main.ts", backend: "llvm" }),
  },
  dependencies: {
    "linux-gnu": { from: "pkg-config", packages: ["gtk4"] },
  },
});
