import {
  createContext,
  createElement,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { safeGetStorageItem, safeSetStorageItem } from "./storage";

export type ThemeMode = "auto" | "light" | "dark";

export const THEME_STORAGE_KEY = "rtkk-theme";
const LEGACY_THEME_STORAGE_KEY = "rtkk.theme.v1";

function normalizeThemeMode(value: unknown): ThemeMode | null {
  if (value === "auto" || value === "light" || value === "dark") {
    return value;
  }
  if (value === "system") {
    return "auto";
  }
  return null;
}

function getSystemPrefersDark(): boolean {
  try {
    if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
      return window.matchMedia("(prefers-color-scheme: dark)").matches;
    }
  } catch {
    // Ignore matchMedia failures in restricted environments.
  }
  return false;
}

function resolveIsDark(mode: ThemeMode): boolean {
  if (mode === "dark") {
    return true;
  }
  if (mode === "light") {
    return false;
  }
  return getSystemPrefersDark();
}

export function loadStoredThemeMode(): ThemeMode {
  const direct = normalizeThemeMode(safeGetStorageItem(THEME_STORAGE_KEY));
  if (direct) {
    return direct;
  }
  const legacyRaw = safeGetStorageItem(LEGACY_THEME_STORAGE_KEY);
  if (legacyRaw) {
    try {
      const parsed: unknown = JSON.parse(legacyRaw);
      if (typeof parsed === "object" && parsed !== null) {
        const legacyMode = normalizeThemeMode((parsed as Record<string, unknown>)["mode"]);
        if (legacyMode) {
          return legacyMode;
        }
      }
    } catch {
      // Fall back to auto theme.
    }
  }
  return "auto";
}

function syncThemeDom(isDark: boolean, freezeTransitions = true): void {
  if (typeof document === "undefined" || !document.documentElement) {
    return;
  }
  const root = document.documentElement;
  let styleEl: HTMLStyleElement | null = null;
  if (freezeTransitions && document.head) {
    styleEl = document.createElement("style");
    styleEl.setAttribute("data-rtkk-theme-freeze", "1");
    styleEl.textContent =
      "*, *::before, *::after { transition: none !important; animation-duration: 0.001ms !important; }";
    document.head.appendChild(styleEl);
  }

  if (isDark) {
    root.setAttribute("data-theme", "dark");
    root.style.colorScheme = "dark";
  } else {
    root.removeAttribute("data-theme");
    root.style.colorScheme = "light";
  }

  if (freezeTransitions && document.body && typeof window !== "undefined") {
    void window.getComputedStyle(document.body).backgroundColor;
  }

  if (styleEl) {
    const cleanup = () => {
      styleEl?.remove();
    };
    if (typeof window !== "undefined" && typeof window.requestAnimationFrame === "function") {
      window.requestAnimationFrame(() => {
        window.requestAnimationFrame(cleanup);
      });
    } else {
      cleanup();
    }
  }
}

export function applyThemeMode(mode: ThemeMode): void {
  syncThemeDom(resolveIsDark(mode), false);
}

export function formatThemeLabel(mode: ThemeMode): string {
  if (mode === "auto") {
    return "跟随系统";
  }
  return mode === "dark" ? "暗色" : "亮色";
}

interface ThemeContextValue {
  mode: ThemeMode;
  isDark: boolean;
  setMode: (mode: ThemeMode) => void;
  toggleTheme: () => void;
}

const ThemeContext = createContext<ThemeContextValue | null>(null);

export function ThemeProvider({ children }: { children: ReactNode }) {
  const [mode, setModeState] = useState<ThemeMode>(() => loadStoredThemeMode());
  const [systemDark, setSystemDark] = useState<boolean>(() => getSystemPrefersDark());

  const isDark = mode === "dark" ? true : mode === "light" ? false : systemDark;

  useEffect(() => {
    syncThemeDom(isDark, false);
  }, [isDark]);

  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") {
      return;
    }
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const onChange = (ev: MediaQueryListEvent) => {
      setSystemDark(ev.matches);
    };
    if (typeof media.addEventListener === "function") {
      media.addEventListener("change", onChange);
      return () => media.removeEventListener("change", onChange);
    }
    return undefined;
  }, []);

  const setMode = useCallback((next: ThemeMode) => {
    const nextDark = resolveIsDark(next);
    syncThemeDom(nextDark, true);
    safeSetStorageItem(THEME_STORAGE_KEY, next);
    setModeState(next);
  }, []);

  const toggleTheme = useCallback(() => {
    setModeState((cur) => {
      const sysDark = getSystemPrefersDark();
      let next: ThemeMode;
      if (cur === "auto") {
        next = sysDark ? "light" : "dark";
      } else if (sysDark) {
        next = cur === "light" ? "dark" : "auto";
      } else {
        next = cur === "dark" ? "light" : "auto";
      }
      const nextDark = resolveIsDark(next);
      syncThemeDom(nextDark, true);
      safeSetStorageItem(THEME_STORAGE_KEY, next);
      return next;
    });
  }, []);

  const value = useMemo<ThemeContextValue>(
    () => ({
      mode,
      isDark,
      setMode,
      toggleTheme,
    }),
    [mode, isDark, setMode, toggleTheme],
  );

  return createElement(ThemeContext.Provider, { value }, children);
}

export function useTheme(): ThemeContextValue {
  const ctx = useContext(ThemeContext);
  if (!ctx) {
    throw new Error("useTheme must be called inside ThemeProvider");
  }
  return ctx;
}
