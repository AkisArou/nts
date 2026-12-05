import {defineConfig, app} from "@nts/config";
export default defineConfig({
  products: {
    c: app.gtk({entry: "./src/main.ts", backend: "c"}),
    llvm: app.gtk({entry: "./src/main.ts", backend: "llvm"}),
  },
  dependencies: {"linux-gnu": {from: "pkg-config", packages: ["gtk4"]}},
});
