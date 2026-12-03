import type { components } from "@/types/api";

type PersonResponse = components["schemas"]["PersonResponse"];

const defaults: PersonResponse = {
  id: "person-1",
  name: "Test Person",
  credit_count: 0,
  created_at: 0,
  updated_at: 0,
};

export function makePerson(overrides: Partial<PersonResponse> = {}): PersonResponse {
  return { ...defaults, ...overrides };
}
