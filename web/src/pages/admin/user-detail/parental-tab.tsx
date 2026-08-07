import type { Dispatch, SetStateAction } from "react";
import { FIELD_INPUT_CLASSES as adminInputClasses } from "@/lib/constants";
import { Select } from "@/components/ui/select";
import { CONTENT_RATINGS } from "@/lib/constants";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface ParentalTabProps {
  maxRating: string;
  setMaxRating: Dispatch<SetStateAction<string>>;
  pin: string;
  setPin: Dispatch<SetStateAction<string>>;
}

/** Parental-controls tab — maximum content rating + session PIN. */
export function ParentalTab({ maxRating, setMaxRating, pin, setPin }: ParentalTabProps) {
  return (
    <section className="space-y-5" aria-label={strings.admin.users.parental}>
      <div className="space-y-2">
        <label htmlFor="max-rating" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
          {strings.admin.users.maxRating}
        </label>
        <Select
          id="max-rating"
          value={maxRating}
          onChange={(event) => setMaxRating(event.target.value)}
          options={[{ value: "", label: strings.admin.users.noLimit }, ...CONTENT_RATINGS.map((rating) => ({ value: rating, label: rating }))]}
          className="w-full"
        />
      </div>
      <div className="space-y-2">
        <label htmlFor="pin" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
          {strings.admin.users.pin}
        </label>
        <input
          id="pin"
          type="password"
          inputMode="numeric"
          maxLength={8}
          value={pin}
          onChange={(event) => setPin(event.target.value.replace(/\D/g, ""))}
          placeholder={strings.admin.users.pinPlaceholder}
          className={cn(adminInputClasses, "py-2")}
        />
        <p className="text-xs text-on-surface-variant">{strings.admin.users.pinHint}</p>
      </div>
    </section>
  );
}
