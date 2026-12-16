import { AlertCircle, Eye, EyeOff, KeyRound, Moon, Sun } from "lucide-react";
import { useEffect, useState, type FormEvent } from "react";
import { AutoThemeIcon } from "../components/layout/TopBar";
import { Button } from "../components/primitives/Button";
import { fetchHealth, loginWithToken, type HealthResponse } from "../lib/api/auth";
import { ApiClientError } from "../lib/api/client";
import { formatUptimeSecs } from "../lib/format";
import { formatThemeLabel, useTheme } from "../lib/theme";

export interface LoginPageProps {
  onLoginSuccess: () => void;
}

export function LoginPage({ onLoginSuccess }: LoginPageProps) {
  const { mode, toggleTheme } = useTheme();
  const [token, setToken] = useState("");
  const [reveal, setReveal] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [health, setHealth] = useState<HealthResponse | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    fetchHealth(controller.signal)
      .then((res) => setHealth(res))
      .catch(() => setHealth(null));
    return () => controller.abort();
  }, []);

  const handleSubmit = async (evt: FormEvent<HTMLFormElement>) => {
    evt.preventDefault();
    const trimmed = token.trim();
    if (!trimmed) {
      setErrorMsg("管理令牌不能为空");
      return;
    }
    setSubmitting(true);
    setErrorMsg(null);
    try {
      const res = await loginWithToken(trimmed);
      if (res.authenticated) {
        onLoginSuccess();
      } else {
        setErrorMsg("认证未通过");
      }
    } catch (err) {
      if (err instanceof ApiClientError) {
        setErrorMsg(`${err.message} (${err.code})`);
      } else {
        setErrorMsg("网络请求异常");
      }
    } finally {
      setSubmitting(false);
    }
  };

  const themeLabel = formatThemeLabel(mode);

  return (
    <div
      className="min-h-screen w-full flex flex-col rtkk-auth-stage overflow-hidden"
      style={{ color: "var(--text)" }}
    >
      <header className="relative z-10 flex items-center justify-between gap-2 px-5 md:px-6 py-4 shrink-0">
        <div className="flex items-center gap-2 min-w-0">
          {health ? (
            <span className="park-badge tabular-nums font-mono-code">
              v{health.version} · {formatUptimeSecs(health.uptime_secs)}
            </span>
          ) : null}
        </div>
        <button
          type="button"
          onClick={toggleTheme}
          aria-label={`切换主题：${themeLabel}`}
          title={`主题：${themeLabel}`}
          data-testid="login-theme-btn"
          className="inline-flex h-8 w-8 items-center justify-center rounded-md rtkk-btn-tonal cursor-pointer transition-colors"
          style={{ color: "var(--text-muted)" }}
        >
          {mode === "auto" ? (
            <AutoThemeIcon />
          ) : mode === "dark" ? (
            <Moon size={16} />
          ) : (
            <Sun size={16} />
          )}
        </button>
      </header>

      <main className="relative z-10 flex-1 flex flex-col items-center justify-center px-4 pb-12">
        <div className="w-full max-w-[400px] space-y-6">
          <div className="flex flex-col items-center text-center space-y-2.5 select-none">
            <span
              className="inline-flex h-11 w-11 items-center justify-center rounded-xl"
              style={{
                backgroundColor: "var(--accent)",
                color: "var(--accent-fg)",
                boxShadow:
                  "0 10px 28px -6px color-mix(in srgb, var(--accent) 55%, transparent), inset 0 1px 0 rgba(255, 255, 255, 0.32)",
              }}
            >
              <KeyRound size={20} />
            </span>
            <div className="space-y-1">
              <div className="text-xl font-semibold tracking-tight" style={{ color: "var(--text)" }}>
                RTKK
              </div>
              <h1 className="text-xs font-medium m-0" style={{ color: "var(--text-muted)" }}>
                控制台认证
              </h1>
            </div>
          </div>

          <div className="w-full rounded-2xl border p-6 sm:p-7 rtkk-glass-card">
            <form onSubmit={handleSubmit} className="space-y-4">
              <input
                type="text"
                name="username"
                autoComplete="username"
                value="admin"
                readOnly
                tabIndex={-1}
                aria-hidden="true"
                className="sr-only"
              />
              <div>
                <label
                  htmlFor="rtkk-admin-token"
                  className="block mb-1.5 text-xs font-medium"
                  style={{ color: "var(--text)" }}
                >
                  管理令牌
                </label>
                <div className="relative flex items-center">
                  <input
                    id="rtkk-admin-token"
                    name="token"
                    type={reveal ? "text" : "password"}
                    value={token}
                    onChange={(e) => setToken(e.target.value)}
                    placeholder="admin.token"
                    autoComplete="current-password"
                    autoFocus
                    className="park-input h-9 font-mono-code pr-9"
                  />
                  <button
                    type="button"
                    aria-label={reveal ? "隐藏令牌" : "显示令牌"}
                    onClick={() => setReveal((prev) => !prev)}
                    className="absolute right-1.5 inline-flex h-6 w-6 items-center justify-center rounded-md rtkk-btn-ghost cursor-pointer"
                  >
                    {reveal ? <EyeOff size={14} /> : <Eye size={14} />}
                  </button>
                </div>
              </div>

              {errorMsg ? (
                <div
                  role="alert"
                  className="p-2.5 rounded-md border flex items-start gap-2 text-xs"
                  style={{
                    backgroundColor: "var(--status-err-bg)",
                    borderColor: "var(--status-err-border)",
                    color: "var(--status-err-fg)",
                  }}
                >
                  <AlertCircle size={15} className="shrink-0 mt-0.5" />
                  <span className="break-words">{errorMsg}</span>
                </div>
              ) : null}

              <div className="pt-1">
                <Button
                  type="submit"
                  variant="primary"
                  disabled={submitting}
                  className="w-full h-9"
                >
                  {submitting ? "验证中…" : "登录"}
                </Button>
              </div>
            </form>
          </div>
        </div>
      </main>

      <footer
        className="relative z-10 text-center text-[11px] py-3 tabular-nums font-mono-code"
        style={{ color: "var(--text-muted)" }}
      >
        {typeof window !== "undefined" ? window.location.host : ""}
      </footer>
    </div>
  );
}
