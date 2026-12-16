import type { JobStatus } from "./api/enums";

const JOB_KIND_TITLES: Readonly<Record<string, string>> = {
  playbook_deploy: "部署集群",
  playbook_cleanup: "清理集群",
  playbook_harden: "优化加固",
  "playbook_scale-add": "扩容节点",
  "playbook_scale-remove": "缩容节点",
  "playbook_renew-certs": "续期证书",
  playbook_download: "下载离线组件",
  artifacts_download: "下载离线组件",
  registry_pull: "拉取容器镜像",
  registry_push: "推送镜像至私库",
  harbor_mirror_import: "导入额外镜像",
  prep_hosts: "同步主机名与 Hosts",
};

export type JobCategory = "cluster" | "artifacts" | "certs";

export function classifyJobCategory(kind: string): JobCategory {
  if (
    kind === "artifacts_download" ||
    kind === "playbook_download" ||
    kind === "registry_pull" ||
    kind === "registry_push" ||
    kind === "harbor_mirror_import"
  ) {
    return "artifacts";
  }
  if (kind === "playbook_renew-certs" || kind.startsWith("pki_")) {
    return "certs";
  }
  return "cluster";
}

export function jobCategoryLabel(category: JobCategory): string {
  switch (category) {
    case "artifacts":
      return "制品镜像";
    case "certs":
      return "证书维护";
    case "cluster":
      return "集群编排";
  }
}

const PLAY_NAME_MAP: ReadonlyArray<readonly [string, string]> = [
  // deploy.yaml
  ["Play 0b -", "清理外部 Etcd（重装）"],
  ["Play 0 -", "重装前清理"],
  ["Play 1 - Preflight Debian 13", "系统预检与内核基线"],
  ["Play 2b -", "重启容器运行时"],
  ["Play 2 - Install Containerd", "安装运行时与 K8s 组件"],
  ["Play 3 - Deploy High Availability Etcd", "部署高可用 Etcd"],
  ["Play 4 - Deploy Kubernetes Control Plane", "初始化控制平面"],
  ["Play 5b -", "控制面调度策略"],
  ["Play 5 - Join Kubernetes Worker", "加入工作节点"],
  ["Play 6b -", "清理代理与 DNS 残留"],
  ["Play 6 - Deploy Pluggable CNI", "部署网络与核心插件"],
  ["Play 7 - Backup Etcd", "备份 Etcd 配置"],
  ["Play 8 - Backup Control Plane", "备份控制面配置"],
  ["Play 9 - Backup Common Node", "备份节点配置"],
  // cleanup.yaml
  ["Play 1 - Six-Stage Deep Cleanup", "集群节点深度清理"],
  ["Play 1b - Restore Pre-K8s Host Baseline", "还原集群节点宿主机基线"],
  ["Play 1c - Verify Zero-Residue Cleanliness", "校验零残留与可选重启"],
  ["Play 2 - Deep Cleanup on Dedicated External Etcd", "外部 Etcd 节点清理"],
  ["Play 2b - Restore Pre-K8s Host Baseline", "还原外部 Etcd 宿主机基线"],
  ["Play 2c - Verify Zero-Residue Cleanliness", "校验 Etcd 节点零残留"],
  // download.yaml
  ["Download Kubernetes Offline Artifacts", "下载离线组件与依赖"],
  // harden.yaml
  ["Stage 0b -", "识别控制面 VIP 主节点"],
  ["Stage 0 -", "Etcd 健康检查与备份"],
  ["Stage 1a -", "收敛时间同步与内核参数"],
  ["Stage 1b -", "收敛 CoreDNS 与核心组件"],
  ["Stage 2a-1 -", "滚动加固 Etcd 从节点"],
  ["Stage 2a-2 -", "滚动加固 Etcd 主节点"],
  ["Stage 2a-3 -", "Etcd 压缩与定时快照"],
  ["Stage 2b-1 -", "滚动加固非 VIP 控制面"],
  ["Stage 2b-2 -", "滚动加固 VIP 控制面"],
  ["Stage 3a -", "收敛 Cilium 与本地 DNS"],
  ["Stage 3b -", "清理旧网络接口残留"],
  ["Stage 3c -", "滚动更新 Kubelet 调优"],
  // renew-certs.yaml
  ["Stage 0a -", "Etcd 证书预检与备份"],
  ["Stage 1a -", "签发 API Server Etcd 证书"],
  ["Stage 1b -", "分发 Etcd 客户端证书"],
  ["Stage 1c -", "滚动续期 Etcd 从节点证书"],
  ["Stage 1d -", "滚动续期 Etcd 主节点证书"],
  ["Stage 2a -", "滚动续期非 VIP 控制面证书"],
  ["Stage 2b -", "滚动续期 VIP 控制面证书"],
  ["Stage 2c -", "同步刷新 Kubeconfig 备份"],
  ["Stage 3 - Renew Cilium", "续期 Hubble TLS 证书"],
  // scale-add.yaml
  ["Scale-Add Stage 1 -", "校验控制面并签发加入令牌"],
  ["Scale-Add Stage 2 -", "全集群同步 /etc/hosts"],
  ["Scale-Add Stage 3 -", "初始化并加入新工作节点"],
  // scale-remove.yaml
  ["Scale-Remove Stage 1 -", "驱逐待缩容工作节点"],
  ["Scale-Remove Stage 2 -", "重置并清理待缩容节点"],
  ["Scale-Remove Stage 2b -", "还原缩容节点宿主机基线"],
  ["Scale-Remove Stage 3 -", "从集群删除节点对象"],
];

export function formatJobTitle(kind: string, rawTitle?: string | null): string {
  const mapped = JOB_KIND_TITLES[kind];
  if (mapped) {
    return mapped;
  }
  if (rawTitle && rawTitle.trim().length > 0) {
    return rawTitle.trim();
  }
  return kind;
}

export function formatPlayName(rawName: string): string {
  for (const [prefix, label] of PLAY_NAME_MAP) {
    if (rawName.startsWith(prefix)) {
      return label;
    }
  }
  return rawName.replace(/^(Play|Stage|Scale-Add Stage|Scale-Remove Stage)\s+[\w.-]+\s*-\s*/i, "");
}

export function formatShortJobId(id: string): string {
  const parts = id.split("_");
  const tail = parts[parts.length - 1];
  return tail && tail.length >= 6 ? tail.slice(0, 8) : id.slice(-8);
}

export function jobStatusLabel(status: JobStatus): string {
  switch (status) {
    case "queued":
      return "排队中";
    case "running":
      return "运行中";
    case "succeeded":
      return "成功";
    case "failed":
      return "失败";
    case "cancelled":
      return "已取消";
  }
}

export function jobStatusBadgeClass(status: JobStatus): string {
  switch (status) {
    case "succeeded":
      return "park-badge park-badge-ok";
    case "failed":
      return "park-badge park-badge-err";
    case "running":
      return "park-badge park-badge-blue";
    case "queued":
      return "park-badge park-badge-warn";
    default:
      return "park-badge";
  }
}

export function extractErrorHeadline(stderr: string, stdout = ""): string {
  const source = stderr.trim() || stdout.trim();
  if (!source) {
    return "命令返回非零状态码";
  }
  const lines = source
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter(
      (l) =>
        l.length > 0 &&
        !l.startsWith("To see the stack trace") &&
        !l.startsWith("W0") &&
        !l.startsWith("W1"),
    );

  const prioritized = lines.filter(
    (l) =>
      /\berror\b|\[ERROR|failed|fatal|not found|connection refused|permission denied|timed out|no such file/i.test(
        l,
      ),
  );
  const picked = prioritized.length > 0 ? prioritized.slice(-3) : lines.slice(-3);
  return picked.join("\n");
}
