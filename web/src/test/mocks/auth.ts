/**
 * Auth-hook return-value factories. Use inside vi.mock("@/hooks/use-auth") to
 * avoid writing the same { data, error, isLoading } shape in every test.
 *
 *   vi.mock("@/hooks/use-auth", () => ({
 *     useCurrentUser: vi.fn(() => authSession()),
 *     useLogin: () => ({ mutateAsync: vi.fn(), isPending: false, error: null }),
 *   }));
 */

interface SessionOverrides {
  id?: string;
  username?: string;
  display_name?: string;
  is_admin?: boolean;
  /** Persona kind for the embedded profile; defaults to "standard". */
  kind?: string;
  avatar_key?: string | null;
  theme_id?: string | null;
}

/** An authenticated admin session (default: id "u1", username "admin"). */
export function authSession(overrides: SessionOverrides = {}) {
  const { kind = "standard", avatar_key = null, theme_id = null, ...user } = overrides;
  return {
    data: {
      id: "u1",
      username: "admin",
      display_name: "Admin",
      is_admin: true,
      ...user,
      profile: {
        id: "p1",
        display_name: user.display_name ?? "Admin",
        kind,
        avatar_key,
        theme_id,
        max_content_rating: null,
        created_at: 0,
        updated_at: 0,
      },
    },
    error: undefined,
    isLoading: false,
  } as const;
}

/** No session — the API returned 401. */
export function noSession() {
  return {
    data: undefined,
    error: { code: "unauthorized", message: "no session" },
    isLoading: false,
  } as const;
}
