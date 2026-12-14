import { useCallback, useEffect, useState } from "react";
import { AppShell } from "./components/layout/AppShell";
import { ToastProvider } from "./components/primitives/Toast";
import { ActiveClusterProvider } from "./hooks/useActiveCluster";
import {
  fetchAuthMe,
  fetchSystemOverview,
  logoutSession,
  type AuthMeResponse,
} from "./lib/api/auth";
import { setUnauthorizedHandler } from "./lib/api/client";
import { ThemeProvider } from "./lib/theme";
import { resolveRouteByPath } from "./modules/registry";
import { ArtifactsPage } from "./pages/ArtifactsPage";
import { ClusterStudioPage } from "./pages/ClusterStudioPage";
import { LoginPage } from "./pages/LoginPage";
import { OperationsPage } from "./pages/OperationsPage";
import { OverviewPage } from "./pages/OverviewPage";
import { PkiPage } from "./pages/PkiPage";
import { TemplatesPage } from "./pages/TemplatesPage";

function RouterRoot() {
  const [pathname, setPathname] = useState<string>(() =>
    typeof window !== "undefined" ? window.location.pathname : "/overview",
  );
  const [checkingAuth, setCheckingAuth] = useState(true);
  const [authInfo, setAuthInfo] = useState<AuthMeResponse | null>(null);
  const [activeJobsCount, setActiveJobsCount] = useState(0);
  const [selectedJobId, setSelectedJobId] = useState<string | null>(null);
  const [pendingHardenTags, setPendingHardenTags] = useState<string[]>([]);

  const navigate = useCallback((nextPath: string, replace = false) => {
    if (typeof window !== "undefined" && window.location.pathname !== nextPath) {
      if (replace) {
        window.history.replaceState(null, "", nextPath);
      } else {
        window.history.pushState(null, "", nextPath);
      }
    }
    setPathname(nextPath);
  }, []);

  useEffect(() => {
    const onPopState = () => {
      setPathname(window.location.pathname);
    };
    window.addEventListener("popstate", onPopState);
    return () => {
      window.removeEventListener("popstate", onPopState);
    };
  }, []);

  useEffect(() => {
    setUnauthorizedHandler(() => {
      setAuthInfo(null);
      navigate("/login", true);
    });
    return () => {
      setUnauthorizedHandler(null);
    };
  }, [navigate]);

  const refreshSession = useCallback(async () => {
    setCheckingAuth(true);
    try {
      const me = await fetchAuthMe();
      if (me.authenticated) {
        setAuthInfo(me);
        if (window.location.pathname === "/login" || window.location.pathname === "/") {
          navigate("/overview", true);
        }
        fetchSystemOverview()
          .then((ov) => setActiveJobsCount(ov.active_cluster_jobs + ov.active_global_jobs))
          .catch(() => setActiveJobsCount(0));
      } else {
        setAuthInfo(null);
        navigate("/login", true);
      }
    } catch {
      setAuthInfo(null);
      navigate("/login", true);
    } finally {
      setCheckingAuth(false);
    }
  }, [navigate]);

  useEffect(() => {
    void refreshSession();
  }, [refreshSession]);

  useEffect(() => {
    if (!authInfo) {
      return;
    }
    fetchSystemOverview()
      .then((ov) => setActiveJobsCount(ov.active_cluster_jobs + ov.active_global_jobs))
      .catch(() => setActiveJobsCount(0));
  }, [pathname, authInfo]);

  const handleLoginSuccess = useCallback(() => {
    void refreshSession().then(() => {
      navigate("/overview", true);
    });
  }, [refreshSession, navigate]);

  const handleLogout = useCallback(async () => {
    try {
      await logoutSession();
    } catch {
      /* session cleared locally regardless */
    }
    setAuthInfo(null);
    setActiveJobsCount(0);
    setSelectedJobId(null);
    setPendingHardenTags([]);
    navigate("/login", true);
  }, [navigate]);

  const handleTriggerHarden = useCallback(
    (tags: string[]) => {
      setPendingHardenTags(tags);
      navigate("/operations");
    },
    [navigate],
  );

  if (checkingAuth) {
    return (
      <div
        className="min-h-screen w-full flex items-center justify-center p-6"
        style={{ backgroundColor: "var(--bg)", color: "var(--text-muted)" }}
      >
        <div className="w-full max-w-sm space-y-3" role="status" aria-label="会话检查中">
          <div className="park-skeleton h-10" />
          <div className="park-skeleton h-28" />
        </div>
      </div>
    );
  }

  const route = resolveRouteByPath(pathname);

  if (!authInfo || route.key === "login") {
    return <LoginPage onLoginSuccess={handleLoginSuccess} />;
  }

  return (
    <ActiveClusterProvider>
      <AppShell
        currentPath={route.path}
        authInfo={authInfo}
        activeJobsCount={activeJobsCount}
        onNavigate={(p) => navigate(p)}
        onLogout={() => void handleLogout()}
      >
        {route.key === "overview" ? (
          <OverviewPage
            onNavigate={(p) => navigate(p)}
            onSelectJob={(jobId) => setSelectedJobId(jobId)}
            onTriggerHarden={handleTriggerHarden}
          />
        ) : route.key === "studio" ? (
          <ClusterStudioPage />
        ) : route.key === "templates" ? (
          <TemplatesPage onNavigate={(p) => navigate(p)} />
        ) : route.key === "artifacts" ? (
          <ArtifactsPage dataDir={authInfo.data_dir} onNavigate={(p) => navigate(p)} />
        ) : route.key === "operations" ? (
          <OperationsPage
            selectedJobId={selectedJobId}
            onSelectJob={setSelectedJobId}
            initialHardenTags={pendingHardenTags}
            onConsumeInitialHardenTags={() => setPendingHardenTags([])}
          />
        ) : (
          <PkiPage
            onNavigate={(p) => navigate(p)}
            onSelectJob={(jobId) => setSelectedJobId(jobId)}
          />
        )}
      </AppShell>
    </ActiveClusterProvider>
  );
}

export function App() {
  return (
    <ThemeProvider>
      <ToastProvider>
        <RouterRoot />
      </ToastProvider>
    </ThemeProvider>
  );
}
