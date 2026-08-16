import type { components } from "@/types/api";

type UserResponse = components["schemas"]["UserResponse"];

const defaults: UserResponse = {
  id: "u-1",
  username: "user",
  display_name: null,
  is_admin: false,
  max_content_rating: null,
  created_at: 1_700_000_000,
  updated_at: 1_700_000_000,
};

export function makeUser(overrides: Partial<UserResponse> = {}): UserResponse {
  return { ...defaults, ...overrides };
}
