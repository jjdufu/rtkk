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
import { buildClusterPath, resolveRoute } from "./modules/registry";
import { ArtifactsPage } from "./pages/ArtifactsPage";
import { ClustersPage } from "./pages/ClustersPage";
import { ClusterWorkspacePage } from "./pages/ClusterWorkspacePage";
import { JobDetailPage } from "./pages/JobDetailPage";
import { JobsPage } from "./pages/JobsPage";
import { LoginPage } from "./pages/LoginPage";

function RouterRoot() {
  const [pathname, setPathname] = useState<string>(() =>
    typeof window !== "undefined" ? window.location.pathname : "/clusters",
  );
  const [checkingAuth, setCheckingAuth] = useState(true);
  const [authInfo, setAuthInfo] = useState<AuthMeResponse | null>(null);
  const [activeJobsCount, setActiveJobsCount] = useState(0);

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
        if (
          window.location.pathname === "/login" ||
          window.location.pathname === "/" ||
          window.location.pathname === "/overview"
        ) {
          navigate("/clusters", true);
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
      navigate("/clusters", true);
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
    navigate("/login", true);
  }, [navigate]);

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

  const resolved = resolveRoute(pathname);

  if (!authInfo || resolved.entry.key === "login") {
    return <LoginPage onLoginSuccess={handleLoginSuccess} />;
  }

  return (
    <ActiveClusterProvider>
      <AppShell
        activeRouteKey={resolved.entry.key}
        pageTitle={resolved.entry.label}
        authInfo={authInfo}
        activeJobsCount={activeJobsCount}
        onNavigate={(p) => navigate(p)}
        onClusterCreatedOrImported={(cid) => navigate(buildClusterPath(cid, "config"))}
        onClusterDeleted={(cid) => {
          if (resolved.clusterId === cid) {
            navigate("/clusters", true);
          }
        }}
        onLogout={() => void handleLogout()}
      >
        {resolved.entry.key === "clusters" ? (
          <ClustersPage onNavigate={(p) => navigate(p)} />
        ) : resolved.entry.key === "cluster_detail" && resolved.clusterId ? (
          <ClusterWorkspacePage
            clusterId={resolved.clusterId}
            activeTab={resolved.clusterTab}
            onNavigate={(p) => navigate(p)}
          />
        ) : resolved.entry.key === "artifacts" ? (
          <ArtifactsPage dataDir={authInfo.data_dir} onNavigate={(p) => navigate(p)} />
        ) : resolved.entry.key === "job_detail" && resolved.jobId ? (
          <JobDetailPage jobId={resolved.jobId} onNavigate={(p) => navigate(p)} />
        ) : (
          <JobsPage onNavigate={(p) => navigate(p)} />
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
