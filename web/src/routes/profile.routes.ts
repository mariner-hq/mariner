import { createRoute } from "@tanstack/react-router";
import { shellRoute } from "./layout.routes";
import { ProfilePage } from "@/features/profile/ProfilePage";

/** The caller's own profile page — reachable from the account
 *  capsule for every account. */
export const profileRoute = createRoute({
  getParentRoute: () => shellRoute,
  path: "/profile",
  component: ProfilePage,
});
