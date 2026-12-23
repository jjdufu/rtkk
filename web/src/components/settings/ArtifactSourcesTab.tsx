import { Plus, RotateCcw, Save, Sparkles, Trash2 } from "lucide-react";
import { useCallback, useEffect, useMemo, useState } from "react";
import { ApiClientError } from "../../lib/api/client";
import type { TargetArch } from "../../lib/api/enums";
import {
  deleteArtifactSources,
  fetchArtifactSources,
  saveArtifactSources,
  type ArtifactSources,
} from "../../lib/api/settings";
import { formatTimestampMs } from "../../lib/format";
import { Button, IconButton } from "../primitives/Button";
import { ConfirmModal } from "../primitives/ConfirmModal";
import { Select, type SelectOption } from "../primitives/Select";
import { StateView } from "../primitives/StateView";
import { Switch } from "../primitives/Switch";
import { useToast } from "../primitives/Toast";

const ARCH_OPTIONS: readonly SelectOption[] = [
  { value: "amd64", label: "amd64 (x86_64)" },
  { value: "arm64", label: "arm64 (aarch64)" },
];

interface MirrorEntry {
  key: string;
  value: string;
}

const LOCAL_FALLBACK_PLACEHOLDER = "https://localhost/mirror";

export function ArtifactSourcesTab() {
  const { pushToast } = useToast();

  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [configured, setConfigured] = useState(false);
  const [updatedAtMs, setUpdatedAtMs] = useState<number | null>(null);
  const [officialDefaults, setOfficialDefaults] = useState<ArtifactSources | null>(null);

  const [downloadArch, setDownloadArch] = useState<TargetArch>("amd64");
  const [k8sUrl, setK8sUrl] = useState("");
  const [githubUrl, setGithubUrl] = useState("");
  const [helmUrl, setHelmUrl] = useState("");
  const [ciliumUrl, setCiliumUrl] = useState("");
  const [timeoutDraft, setTimeoutDraft] = useState("600");
  const [retriesDraft, setRetriesDraft] = useState("3");
  const [concurrencyDraft, setConcurrencyDraft] = useState("4");
  const [insecure, setInsecure] = useState(false);
  const [mirrors, setMirrors] = useState<MirrorEntry[]>([]);
  const [savedSnapshot, setSavedSnapshot] = useState("");

  const [saving, setSaving] = useState(false);
  const [resetOpen, setResetOpen] = useState(false);
  const [resetting, setResetting] = useState(false);

  const currentSnapshot = useMemo(
    () =>
      JSON.stringify({
        downloadArch,
        k8sUrl: k8sUrl.trim(),
        githubUrl: githubUrl.trim(),
        helmUrl: helmUrl.trim(),
        ciliumUrl: ciliumUrl.trim(),
        timeoutDraft: timeoutDraft.trim(),
        retriesDraft: retriesDraft.trim(),
        concurrencyDraft: concurrencyDraft.trim(),
        insecure,
        mirrors: mirrors.map((m) => [m.key.trim(), m.value.trim()]),
      }),
    [
      downloadArch,
      k8sUrl,
      githubUrl,
      helmUrl,
      ciliumUrl,
      timeoutDraft,
      retriesDraft,
      concurrencyDraft,
      insecure,
      mirrors,
    ],
  );
  const hasUnsavedChanges = savedSnapshot.length > 0 && currentSnapshot !== savedSnapshot;

  const applyForm = useCallback((src: ArtifactSources) => {
    setDownloadArch(src.download_arch === "arm64" ? "arm64" : "amd64");
    setK8sUrl(src.k8s_base_url);
    setGithubUrl(src.github_base_url);
    setHelmUrl(src.helm_base_url);
    setCiliumUrl(src.cilium_helm_base_url);
    setTimeoutDraft(String(src.http_timeout_secs));
    setRetriesDraft(String(src.retries));
    setConcurrencyDraft(String(src.layer_concurrency));
    setInsecure(src.insecure);
    setMirrors(
      Object.entries(src.source_mirrors).map(([k, v]) => ({
        key: k,
        value: v,
      })),
    );
  }, []);

  const loadSources = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const res = await fetchArtifactSources();
      setConfigured(res.configured);
      setUpdatedAtMs(res.updated_at_ms);
      setOfficialDefaults(res.official_defaults);
      if (res.sources) {
        applyForm(res.sources);
        setSavedSnapshot(
          JSON.stringify({
            downloadArch: res.sources.download_arch === "arm64" ? "arm64" : "amd64",
            k8sUrl: res.sources.k8s_base_url.trim(),
            githubUrl: res.sources.github_base_url.trim(),
            helmUrl: res.sources.helm_base_url.trim(),
            ciliumUrl: res.sources.cilium_helm_base_url.trim(),
            timeoutDraft: String(res.sources.http_timeout_secs),
            retriesDraft: String(res.sources.retries),
            concurrencyDraft: String(res.sources.layer_concurrency),
            insecure: res.sources.insecure,
            mirrors: Object.entries(res.sources.source_mirrors).map(([k, v]) => [k.trim(), v.trim()]),
          }),
        );
      } else {
        setDownloadArch("amd64");
        setK8sUrl("");
        setGithubUrl("");
        setHelmUrl("");
        setCiliumUrl("");
        setTimeoutDraft(String(res.official_defaults.http_timeout_secs));
        setRetriesDraft(String(res.official_defaults.retries));
        setConcurrencyDraft(String(res.official_defaults.layer_concurrency));
        setInsecure(res.official_defaults.insecure);
        setMirrors([]);
        setSavedSnapshot(
          JSON.stringify({
            downloadArch: "amd64",
            k8sUrl: "",
            githubUrl: "",
            helmUrl: "",
            ciliumUrl: "",
            timeoutDraft: String(res.official_defaults.http_timeout_secs),
            retriesDraft: String(res.official_defaults.retries),
            concurrencyDraft: String(res.official_defaults.layer_concurrency),
            insecure: res.official_defaults.insecure,
            mirrors: [],
          }),
        );
      }
    } catch (err) {
      setError(err instanceof ApiClientError ? `${err.message} (${err.code})` : "下载源加载失败");
    } finally {
      setLoading(false);
    }
  }, [applyForm]);

  useEffect(() => {
    void loadSources();
  }, [loadSources]);

  const handleApplyOfficialDefaults = () => {
    if (!officialDefaults) {
      return;
    }
    applyForm(officialDefaults);
    pushToast("info", "已填充官方预设，保存后生效");
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      const mirrorMap: Record<string, string> = {};
      for (const entry of mirrors) {
        const k = entry.key.trim();
        const v = entry.value.trim();
        if (k && v) {
          mirrorMap[k] = v;
        }
      }
      const parsedTimeout = Number.parseInt(timeoutDraft.trim(), 10);
      const parsedRetries = Number.parseInt(retriesDraft.trim(), 10);
      const parsedConcurrency = Number.parseInt(concurrencyDraft.trim(), 10);
      const res = await saveArtifactSources({
        download_arch: downloadArch,
        k8s_base_url: k8sUrl.trim(),
        github_base_url: githubUrl.trim(),
        helm_base_url: helmUrl.trim(),
        cilium_helm_base_url: ciliumUrl.trim(),
        source_mirrors: mirrorMap,
        http_timeout_secs: Number.isFinite(parsedTimeout) ? Math.max(1, parsedTimeout) : 600,
        retries: Number.isFinite(parsedRetries) ? Math.max(0, parsedRetries) : 3,
        layer_concurrency: Number.isFinite(parsedConcurrency) ? Math.max(1, parsedConcurrency) : 4,
        insecure,
      });
      setConfigured(res.configured);
      setUpdatedAtMs(res.updated_at_ms);
      setSavedSnapshot(currentSnapshot);
      pushToast("success", "下载源已保存");
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "下载源保存失败");
    } finally {
      setSaving(false);
    }
  };

  const handleReset = async () => {
    setResetting(true);
    try {
      await deleteArtifactSources();
      setResetOpen(false);
      pushToast("success", "已清空全局下载源");
      await loadSources();
    } catch (err) {
      pushToast("error", err instanceof ApiClientError ? err.message : "重置失败");
    } finally {
      setResetting(false);
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2 text-xs">
          <span className={`park-badge ${configured ? "park-badge-ok" : ""}`}>
            {configured ? "自定义覆盖" : "官方默认"}
          </span>
          {updatedAtMs ? (
            <span className="font-mono-code tabular-nums" style={{ color: "var(--text-muted)" }}>
              更新于 {formatTimestampMs(updatedAtMs)}
            </span>
          ) : (
            <span style={{ color: "var(--text-muted)" }}>
              未设置覆盖项，拉取制品时默认直连官方上游地址
            </span>
          )}
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            variant="secondary"
            size="sm"
            icon={<Sparkles size={13} />}
            disabled={!officialDefaults}
            onClick={handleApplyOfficialDefaults}
            data-testid="fill-official-sources-btn"
          >
            官方预设
          </Button>
          <Button
            variant="secondary"
            size="sm"
            icon={<RotateCcw size={13} />}
            disabled={!configured}
            onClick={() => setResetOpen(true)}
          >
            恢复默认
          </Button>
          <Button
            variant="primary"
            size="sm"
            icon={<Save size={13} />}
            disabled={saving || !hasUnsavedChanges}
            onClick={() => void handleSave()}
            data-testid="save-sources-btn"
          >
            {saving ? "保存中…" : "保存"}
          </Button>
        </div>
      </div>

      <StateView loading={loading} error={error} onRetry={() => void loadSources()}>
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-4">
          <div className="park-card p-4 space-y-3">
            <div className="text-xs font-semibold">二进制与 Chart 下载前缀</div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <div>
                <label htmlFor="src-k8s-url" className="block mb-1 text-xs font-medium">
                  Kubernetes
                </label>
                <input
                  id="src-k8s-url"
                  type="text"
                  value={k8sUrl}
                  onChange={(e) => setK8sUrl(e.target.value)}
                  placeholder={officialDefaults?.k8s_base_url ?? LOCAL_FALLBACK_PLACEHOLDER}
                  className="park-input font-mono-code"
                />
              </div>
              <div>
                <label htmlFor="src-github-url" className="block mb-1 text-xs font-medium">
                  GitHub
                </label>
                <input
                  id="src-github-url"
                  type="text"
                  value={githubUrl}
                  onChange={(e) => setGithubUrl(e.target.value)}
                  placeholder={officialDefaults?.github_base_url ?? LOCAL_FALLBACK_PLACEHOLDER}
                  className="park-input font-mono-code"
                />
              </div>
              <div>
                <label htmlFor="src-helm-url" className="block mb-1 text-xs font-medium">
                  Helm
                </label>
                <input
                  id="src-helm-url"
                  type="text"
                  value={helmUrl}
                  onChange={(e) => setHelmUrl(e.target.value)}
                  placeholder={officialDefaults?.helm_base_url ?? LOCAL_FALLBACK_PLACEHOLDER}
                  className="park-input font-mono-code"
                />
              </div>
              <div>
                <label htmlFor="src-cilium-url" className="block mb-1 text-xs font-medium">
                  Cilium Chart
                </label>
                <input
                  id="src-cilium-url"
                  type="text"
                  value={ciliumUrl}
                  onChange={(e) => setCiliumUrl(e.target.value)}
                  placeholder={officialDefaults?.cilium_helm_base_url ?? LOCAL_FALLBACK_PLACEHOLDER}
                  className="park-input font-mono-code"
                />
              </div>
            </div>
          </div>

          <div className="park-card p-4 space-y-3">
            <div className="text-xs font-semibold">传输与并发参数</div>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
              <Select
                label="默认架构"
                value={downloadArch}
                options={ARCH_OPTIONS}
                onChange={(v) => setDownloadArch(v as TargetArch)}
              />
              <div>
                <label htmlFor="src-timeout" className="block mb-1 text-xs font-medium">
                  HTTP 超时 (秒)
                </label>
                <input
                  id="src-timeout"
                  type="number"
                  min={1}
                  value={timeoutDraft}
                  onChange={(e) => setTimeoutDraft(e.target.value)}
                  placeholder="600"
                  className="park-input font-mono-code tabular-nums"
                />
              </div>
              <div>
                <label htmlFor="src-retries" className="block mb-1 text-xs font-medium">
                  重试次数
                </label>
                <input
                  id="src-retries"
                  type="number"
                  min={0}
                  value={retriesDraft}
                  onChange={(e) => setRetriesDraft(e.target.value)}
                  placeholder="3"
                  className="park-input font-mono-code tabular-nums"
                />
              </div>
              <div>
                <label htmlFor="src-concurrency" className="block mb-1 text-xs font-medium">
                  层并发数
                </label>
                <input
                  id="src-concurrency"
                  type="number"
                  min={1}
                  value={concurrencyDraft}
                  onChange={(e) => setConcurrencyDraft(e.target.value)}
                  placeholder="4"
                  className="park-input font-mono-code tabular-nums"
                />
              </div>
            </div>
            <div className="pt-1">
              <Switch
                checked={insecure}
                onChange={setInsecure}
                label="跳过 TLS 校验"
              />
            </div>
          </div>

          <div className="park-card p-4 space-y-3 lg:col-span-2">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-semibold">上游拉取加速映射</span>
              <Button
                variant="secondary"
                size="sm"
                icon={<Plus size={12} />}
                onClick={() => setMirrors((prev) => [...prev, { key: "", value: "" }])}
              >
                新增映射
              </Button>
            </div>
            {mirrors.length === 0 ? (
              <div className="text-xs py-1" style={{ color: "var(--text-muted)" }}>
                未配置镜像拉取加速源
              </div>
            ) : (
              <div className="space-y-2">
                {mirrors.map((row, idx) => (
                  <div key={idx} className="grid grid-cols-1 sm:grid-cols-12 gap-2 items-center">
                    <input
                      type="text"
                      value={row.key}
                      onChange={(e) =>
                        setMirrors((prev) =>
                          prev.map((m, i) => (i === idx ? { ...m, key: e.target.value } : m)),
                        )
                      }
                      placeholder="registry.k8s.io"
                      aria-label="源站域名"
                      className="park-input font-mono-code sm:col-span-5"
                    />
                    <input
                      type="text"
                      value={row.value}
                      onChange={(e) =>
                        setMirrors((prev) =>
                          prev.map((m, i) => (i === idx ? { ...m, value: e.target.value } : m)),
                        )
                      }
                      placeholder="mirror.local/k8s"
                      aria-label="加速前缀"
                      className="park-input font-mono-code sm:col-span-6"
                    />
                    <div className="sm:col-span-1 flex justify-end">
                      <IconButton
                        size="sm"
                        aria-label="删除映射"
                        onClick={() => setMirrors((prev) => prev.filter((_, i) => i !== idx))}
                      >
                        <Trash2 size={12} />
                      </IconButton>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      </StateView>

      <ConfirmModal
        open={resetOpen}
        onOpenChange={setResetOpen}
        title="恢复默认下载源"
        consequence="移除自定义下载前缀与传输覆写后，拉取制品将直连官方上游地址。"
        confirmLabel="恢复默认"
        danger
        busy={resetting}
        onConfirm={() => void handleReset()}
      />
    </div>
  );
}
