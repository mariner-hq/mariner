import { Button } from "../components/ui/button";
import { useCurrentUser, useLogout } from "../hooks/use-auth";

export function HomePage() {
  const { data: user } = useCurrentUser();
  const logout = useLogout();
  const name = user?.display_name ?? user?.username ?? "there";

  return (
    <div className="flex min-h-screen flex-col items-center justify-center gap-4">
      <h1 className="text-2xl font-semibold">Welcome, {name}</h1>
      <p className="text-muted-foreground">Your library will appear here.</p>
      <Button variant="outline" onClick={() => logout.mutate()}>
        Sign out
      </Button>
    </div>
  );
}
