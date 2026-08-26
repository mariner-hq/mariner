import type { components } from "@/types/api";

type ImageVariantResponse = components["schemas"]["ImageVariantResponse"];

const defaults: ImageVariantResponse = {
  id: "image-1",
  kind: "poster",
  provider: "tmdb",
  url: "/api/v1/items/item-1/images/variant/image-1",
  width: 1000,
  height: 1500,
  language: null,
  score: 5,
  cached: true,
  selected: false,
};

/** Build an ImageVariantResponse with sensible defaults. Only override what
 *  differs (the art picker's grid rows). */
export function makeImageVariant(overrides: Partial<ImageVariantResponse> = {}): ImageVariantResponse {
  return { ...defaults, ...overrides };
}
