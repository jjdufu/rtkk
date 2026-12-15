import { forwardRef, type ButtonHTMLAttributes, type ReactNode } from "react";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";
export type ButtonSize = "sm" | "md";

export interface ButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  variant?: ButtonVariant;
  size?: ButtonSize;
  icon?: ReactNode;
}

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(function Button(
  {
    variant = "secondary",
    size = "md",
    icon,
    children,
    className = "",
    style,
    disabled,
    type = "button",
    ...rest
  },
  ref,
) {
  const variantClass =
    variant === "primary"
      ? "rtkk-btn-primary border-transparent"
      : variant === "danger"
        ? "rtkk-btn-danger border"
        : variant === "ghost"
          ? "rtkk-btn-ghost border-transparent"
          : "rtkk-btn-tonal border-transparent text-[var(--text)]";

  const sizeClass = size === "sm" ? "h-7 px-2.5 text-xs" : "h-8 px-3 text-xs";

  return (
    <button
      ref={ref}
      type={type}
      disabled={disabled}
      data-park-button={variant}
      className={`inline-flex items-center justify-center gap-1.5 rounded-md font-medium whitespace-nowrap shrink-0 select-none transition-[background-color,color,box-shadow,opacity,transform] duration-150 ease-out ${
        disabled ? "opacity-45 pointer-events-none" : "cursor-pointer"
      } ${variantClass} ${sizeClass} ${className}`}
      style={style}
      {...rest}
    >
      {icon ? <span className="inline-flex shrink-0 items-center">{icon}</span> : null}
      {children}
    </button>
  );
});

export interface IconButtonProps extends ButtonHTMLAttributes<HTMLButtonElement> {
  size?: "sm" | "md";
  tone?: "ghost" | "tonal";
}

export const IconButton = forwardRef<HTMLButtonElement, IconButtonProps>(function IconButton(
  { size = "sm", tone = "tonal", className = "", disabled, type = "button", children, ...rest },
  ref,
) {
  const sizeClass = size === "sm" ? "h-7 w-7" : "h-8 w-8";
  const toneClass = tone === "ghost" ? "rtkk-btn-ghost" : "rtkk-btn-tonal";
  return (
    <button
      ref={ref}
      type={type}
      disabled={disabled}
      className={`inline-flex items-center justify-center rounded-md shrink-0 select-none transition-[background-color,color,box-shadow,opacity] duration-150 ease-out ${
        disabled ? "opacity-45 pointer-events-none" : "cursor-pointer"
      } ${sizeClass} ${toneClass} ${className}`}
      style={{ color: "var(--text-muted)" }}
      {...rest}
    >
      {children}
    </button>
  );
});
