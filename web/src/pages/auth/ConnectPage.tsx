import { useState } from "react";
import { Hash, Tv } from "lucide-react";
import { AuthCard, AuthField, AuthLayout } from "@/components/auth/AuthLayout";
import { Button } from "@/components/ui/Button";
import { useCurrentUser, useDeviceDecision } from "@/hooks/use-auth";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";

const text = strings.connect;

export function ConnectPage() {
  const { data: viewer, error } = useCurrentUser();
  return (
    <AuthLayout>
      {viewer && !error ? (
        <ConfirmAccount key={viewer.id} id={viewer.id} username={viewer.username} />
      ) : (
        <p role="alert">{strings.auth.sessionUnavailable}</p>
      )}
    </AuthLayout>
  );
}

function ConfirmAccount({ id, username }: { id: string; username: string }) {
  const [input, setInput] = useState("");
  const [review, setReview] = useState(false);
  const decision = useDeviceDecision();
  const compact = input.replace(/[\s-]/g, "").toUpperCase();
  const valid = /^[A-Z0-9]{8}$/.test(compact);
  const code = `${compact.slice(0, 4)}-${compact.slice(4)}`;
  const error = isApiError(decision.error) ? decision.error.code : undefined;
  const changed = error === "conflict" || error === "unauthorized";

  function decide(approve: boolean) {
    decision.mutate({ user_code: code, expected_user_id: id, approve }, {
      onSuccess: () => setInput(""),
    });
  }

  return (
    <AuthCard icon={<Tv size={48} />} title={text.title} subtitle={strings.shell.atUsername(username)}>
      {decision.isSuccess ? (
        <p role="status">{decision.data ? text.approved : text.rejected}</p>
      ) : changed ? (
        <p role="alert">{text.changed}</p>
      ) : review ? (
        <div className="flex flex-col gap-4">
          <p dir="ltr" className="text-center font-mono text-3xl tracking-widest">{code}</p>
          <p>{text.warning}</p>
          {decision.isError && (
            <p role="alert" className="text-error">
              {error === "bad_request" ? text.invalid :
                error === "too_many_requests" ? strings.apiErrors.too_many_requests : strings.common.unknownError}
            </p>
          )}
          <Button variant="accent" disabled={decision.isPending} onClick={() => decide(true)}>
            {text.approve}
          </Button>
          <Button variant="outline" disabled={decision.isPending} onClick={() => decide(false)}>
            {text.reject}
          </Button>
          <Button variant="ghost" disabled={decision.isPending} onClick={() => {
            decision.reset();
            setReview(false);
          }}>
            {strings.common.back}
          </Button>
        </div>
      ) : (
        <form className="flex flex-col gap-5" onSubmit={(event) => {
          event.preventDefault();
          if (valid) setReview(true);
        }}>
          <p>{text.enter}</p>
          <AuthField id="tv-code" label={text.code} icon={<Hash />} dir="ltr"
            autoComplete="off" autoCapitalize="characters" spellCheck={false} maxLength={12}
            value={input} onChange={(event) => setInput(event.target.value)} />
          <Button type="submit" variant="accent" disabled={!valid}>{text.review}</Button>
        </form>
      )}
      <Button variant="ghost" asChild><a href="/profile">{strings.shell.profile.openProfile}</a></Button>
    </AuthCard>
  );
}
