import { Checkbox as ArkCheckbox } from "@ark-ui/react";
import { Check, Minus } from "lucide-react";

export type CheckboxCheckedState = boolean | "indeterminate";

export interface CheckboxProps {
  checked: CheckboxCheckedState;
  onChange: (nextChecked: boolean) => void;
  label?: string;
  description?: string;
  ariaLabel?: string;
  disabled?: boolean;
  card?: boolean;
}

export function Checkbox({
  checked,
  onChange,
  label,
  description,
  ariaLabel,
  disabled = false,
  card = false,
}: CheckboxProps) {
  const isActive = checked === true || checked === "indeterminate";

  return (
    <ArkCheckbox.Root
      checked={checked}
      disabled={disabled}
      onCheckedChange={(details) => {
        onChange(details.checked === true);
      }}
      className={
        card
          ? `flex w-full items-start gap-2.5 rounded-lg border px-3 py-2.5 select-none transition-colors ${
              disabled ? "opacity-45 cursor-not-allowed" : "cursor-pointer"
            }`
          : `inline-flex items-center gap-2 select-none ${
              disabled ? "opacity-45 cursor-not-allowed" : "cursor-pointer"
            }`
      }
      style={
        card
          ? {
              borderColor: isActive
                ? "color-mix(in srgb, var(--accent) 60%, transparent)"
                : "var(--border-subtle)",
              backgroundColor: isActive
                ? "color-mix(in srgb, var(--accent) 8%, var(--surface))"
                : "var(--surface)",
            }
          : undefined
      }
    >
      <ArkCheckbox.Control
        aria-label={ariaLabel ?? label}
        className={`w-4 h-4 rounded-[4px] inline-flex items-center justify-center border shrink-0 transition-colors ${
          card ? "mt-0.5" : ""
        }`}
        style={{
          backgroundColor: isActive ? "var(--accent)" : "var(--control-bg)",
          borderColor: isActive ? "var(--accent)" : "var(--input)",
          color: "#ffffff",
        }}
      >
        <ArkCheckbox.Indicator>
          <Check size={11} strokeWidth={3} />
        </ArkCheckbox.Indicator>
        <ArkCheckbox.Indicator indeterminate>
          <Minus size={11} strokeWidth={3} />
        </ArkCheckbox.Indicator>
      </ArkCheckbox.Control>
      {label || description ? (
        <div className="min-w-0 flex-1">
          {label ? (
            <ArkCheckbox.Label
              className={`block text-xs ${card ? "font-semibold" : ""}`}
              style={{ color: "var(--text)" }}
            >
              {label}
            </ArkCheckbox.Label>
          ) : null}
          {description ? (
            <span
              className="block text-[11px] leading-snug mt-0.5 break-all"
              style={{ color: "var(--text-muted)" }}
            >
              {description}
            </span>
          ) : null}
        </div>
      ) : null}
      <ArkCheckbox.HiddenInput />
    </ArkCheckbox.Root>
  );
}
