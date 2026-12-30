import {projectConfig} from "../gate/reader-inputs/main.ts";

export const JVM_VERIFY_PROGRAMS = Object.freeze([
  projectConfig(new URL("../../tests/programs/a-generator-raise-through-a-frame/tsconfig.json", import.meta.url), "compiled-program"),
  projectConfig(new URL("../../tests/programs/a-walk-into-a-next-that-takes-the-rest/tsconfig.json", import.meta.url), "compiled-program"),
  projectConfig(new URL("../../tests/programs/a-walk-into-a-next-that-takes-the-rest-control/tsconfig.json", import.meta.url), "compiled-program"),
  projectConfig(new URL("../../tests/programs/a-class-method-value-keeps-its-identity/tsconfig.json", import.meta.url), "compiled-program"),
  projectConfig(new URL("../../tests/programs/json-of-a-row-another-kind-was-stored-in/tsconfig.json", import.meta.url), "compiled-program"),
  projectConfig(new URL("../../tests/programs/json-of-a-row-another-kind-was-stored-in-control/tsconfig.json", import.meta.url), "compiled-program"),
  projectConfig(new URL("../../tests/programs/a-rejecting-thenable/tsconfig.json", import.meta.url), "compiled-program"),
  projectConfig(new URL("../../tests/programs/source-date-utc/tsconfig.json", import.meta.url), "compiled-program"),
  projectConfig(new URL("../../tests/programs/json-stringify-fixed-indent/tsconfig.json", import.meta.url), "compiled-program"),
  projectConfig(new URL("../../tests/programs/a-fixed-own-key-walk/tsconfig.json", import.meta.url), "compiled-program"),
  projectConfig(new URL("../../tests/programs/regexp-prioritized-search/tsconfig.json", import.meta.url), "compiled-program"),
]);
