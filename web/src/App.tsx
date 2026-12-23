import { useCallback, useEffect, useState } from "react";
import { AppShell } from "./components/layout/AppShell";
import { ToastProvider } from "./components/primitives/Toast";
import { ActiveClusterProvider, useActiveCluster } from "./hooks/useActiveCluster";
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
import { SettingsPage } from "./pages/SettingsPage";

interface AuthenticatedConsoleProps {
  authInfo: AuthMeResponse;
  pathname: string;
  search: string;
  activeJobsCount: number;
  onNavigate: (path: string, replace?: boolean) => void;
  onLogout: () => void;
}

function AuthenticatedConsole({
  authInfo,
  pathname,
  search,
  activeJobsCount,
  onNavigate,
  onLogout,
}: AuthenticatedConsoleProps) {
  const { clusters, activeClusterId, setActiveClusterId } = useActiveCluster();
  const resolved = resolveRoute(pathname, search);
  const effectiveClusterId = resolved.clusterId ?? activeClusterId;

  useEffect(() => {
    if (
      resolved.clusterId &&
      resolved.clusterId !== activeClusterId &&
      clusters.some((c) => c.id === resolved.clusterId)
    ) {
      setActiveClusterId(resolved.clusterId);
    }
  }, [resolved.clusterId, activeClusterId, clusters, setActiveClusterId]);

  const handleSelectCluster = useCallback(
    (nextClusterId: string) => {
      setActiveClusterId(nextClusterId);
      if (resolved.entry.clusterSubTab) {
        onNavigate(buildClusterPath(nextClusterId, resolved.clusterTab));
      }
    },
    [setActiveClusterId, resolved.entry.clusterSubTab, resolved.clusterTab, onNavigate],
  );

  return (
    <AppShell
      activeRouteKey={resolved.entry.key}
      pageTitle={resolved.entry.label}
      selectedClusterId={effectiveClusterId}
      authInfo={authInfo}
      activeJobsCount={activeJobsCount}
      onNavigate={(p) => onNavigate(p)}
      onClusterCreatedOrImported={(cid) => {
        setActiveClusterId(cid);
        onNavigate(buildClusterPath(cid, "nodes"));
      }}
      onClusterDeleted={(cid) => {
        if (resolved.clusterId === cid) {
          onNavigate("/clusters", true);
        }
      }}
      onLogout={onLogout}
    >
      {resolved.entry.key === "clusters" ? (
        <ClustersPage onNavigate={(p) => onNavigate(p)} />
      ) : resolved.entry.clusterSubTab ? (
        <ClusterWorkspacePage
          clusterId={effectiveClusterId}
          activeTab={resolved.clusterTab}
          onSelectCluster={handleSelectCluster}
          onNavigate={(p) => onNavigate(p)}
        />
      ) : resolved.entry.key === "packages" ? (
        <ArtifactsPage
          mode="packages"
          dataDir={authInfo.data_dir}
          onSelectCluster={handleSelectCluster}
          onNavigate={(p) => onNavigate(p)}
        />
      ) : resolved.entry.key === "images" ? (
        <ArtifactsPage
          mode="images"
          dataDir={authInfo.data_dir}
          onSelectCluster={handleSelectCluster}
          onNavigate={(p) => onNavigate(p)}
        />
      ) : resolved.entry.key === "sources" ? (
        <SettingsPage mode="sources" />
      ) : resolved.entry.key === "assets" ? (
        <SettingsPage mode="assets" />
      ) : resolved.entry.key === "job_detail" && resolved.jobId ? (
        <JobDetailPage jobId={resolved.jobId} onNavigate={(p) => onNavigate(p)} />
      ) : (
        <JobsPage onNavigate={(p) => onNavigate(p)} />
      )}
    </AppShell>
  );
}

function RouterRoot() {
  const [locationState, setLocationState] = useState<{ pathname: string; search: string }>(() =>
    typeof window !== "undefined"
      ? { pathname: window.location.pathname, search: window.location.search }
      : { pathname: "/clusters", search: "" },
  );
  const [checkingAuth, setCheckingAuth] = useState(true);
  const [authInfo, setAuthInfo] = useState<AuthMeResponse | null>(null);
  const [activeJobsCount, setActiveJobsCount] = useState(0);

  const navigate = useCallback((nextPath: string, replace = false) => {
    const [pathOnly, queryPart] = nextPath.split("?");
    const pathname = pathOnly || "/clusters";
    const search = queryPart ? `?${queryPart}` : "";
    if (
      typeof window !== "undefined" &&
      (window.location.pathname !== pathname || window.location.search !== search)
    ) {
      if (replace) {
        window.history.replaceState(null, "", `${pathname}${search}`);
      } else {
        window.history.pushState(null, "", `${pathname}${search}`);
      }
    }
    setLocationState({ pathname, search });
  }, []);

  useEffect(() => {
    const onPopState = () => {
      setLocationState({ pathname: window.location.pathname, search: window.location.search });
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
          navigate("/clusters", true);
        }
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
      return undefined;
    }
    const refreshOverview = () => {
      fetchSystemOverview()
        .then((ov) => setActiveJobsCount(ov.active_cluster_jobs + ov.active_global_jobs))
        .catch(() => setActiveJobsCount(0));
    };
    refreshOverview();
    window.addEventListener("rtkk:refresh-overview", refreshOverview);
    return () => {
      window.removeEventListener("rtkk:refresh-overview", refreshOverview);
    };
  }, [locationState.pathname, authInfo]);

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

  const resolved = resolveRoute(locationState.pathname, locationState.search);
  if (!authInfo || resolved.entry.key === "login") {
    return <LoginPage onLoginSuccess={handleLoginSuccess} />;
  }

  return (
    <ActiveClusterProvider>
      <AuthenticatedConsole
        authInfo={authInfo}
        pathname={locationState.pathname}
        search={locationState.search}
        activeJobsCount={activeJobsCount}
        onNavigate={navigate}
        onLogout={() => void handleLogout()}
      />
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
