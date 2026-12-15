/** @ntsHeader "host.h" */
declare module "host" {
  import type { Opaque } from "c:types";
  /** A C struct the program only passes around: a pointer with no tag. */
  export type Thing = Opaque<"thing">;
  export function thing_make(): Thing;
}
