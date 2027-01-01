/// <reference types="vite/client" />

declare module "virtual:release-history" {
  import type { Release } from "@/lib/changelog";
  const releases: Release[];
  export default releases;
}
