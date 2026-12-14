import { Checkbox as ArkCheckbox } from "@ark-ui/react";
import { Check, Minus } from "lucide-react";

export type CheckboxCheckedState = boolean | "indeterminate";

export interface CheckboxProps {
  checked: CheckboxCheckedState;
  onChange: (nextChecked: boolean) => void;
  label?: string;
  ariaLabel?: string;
  disabled?: boolean;
}

export function Checkbox({ checked, onChange, label, ariaLabel, disabled = false }: CheckboxProps) {
  const isActive = checked === true || checked === "indeterminate";

  return (
    <ArkCheckbox.Root
      checked={checked}
      disabled={disabled}
      onCheckedChange={(details) => {
        onChange(details.checked === true);
      }}
      className={`inline-flex items-center gap-2 select-none ${
        disabled ? "opacity-45 cursor-not-allowed" : "cursor-pointer"
      }`}
    >
      <ArkCheckbox.Control
        aria-label={ariaLabel ?? label}
        className="w-3.5 h-3.5 rounded-[4px] inline-flex items-center justify-center border shrink-0 transition-colors"
        style={{
          backgroundColor: isActive ? "var(--accent)" : "var(--control-bg)",
          borderColor: isActive ? "var(--accent)" : "var(--input)",
          color: "#ffffff",
        }}
      >
        <ArkCheckbox.Indicator>
          <Check size={10} strokeWidth={3} />
        </ArkCheckbox.Indicator>
        <ArkCheckbox.Indicator indeterminate>
          <Minus size={10} strokeWidth={3} />
        </ArkCheckbox.Indicator>
      </ArkCheckbox.Control>
      {label ? (
        <ArkCheckbox.Label className="text-xs" style={{ color: "var(--text)" }}>
          {label}
        </ArkCheckbox.Label>
      ) : null}
      <ArkCheckbox.HiddenInput />
    </ArkCheckbox.Root>
  );
}
