import { createRoute } from "@tanstack/react-router";
import { LoginPage } from "@/pages/auth/LoginPage";
import { RegisterPage } from "@/pages/auth/RegisterPage";
import { rootRoute } from "./layout.routes";

// Sign-in flow (designs area 01: auth & first run).
export const loginRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/login",
  component: LoginPage,
});

// First-run admin registration — closes once the first admin exists (MAR-032).
export const registerRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/register",
  component: RegisterPage,
});
