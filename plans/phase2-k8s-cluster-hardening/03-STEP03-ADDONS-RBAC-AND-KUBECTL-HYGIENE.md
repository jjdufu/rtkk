# 03 · Phase 2 · Step 03：存储最小权限 RBAC、离线 `metrics-server` 与 `kubectl --kubeconfig` 自包含加固

本步骤消除部署期隐式环境变量耦合、收紧存储插件集群级特权并补齐离线指标采集能力（覆盖 **BUG-05、GAP-07**，对应能力 `C33`）。

---

## 1. 文件变更清单（`squad-ops-qa` 独占作用域）

| 动作 | 文件路径 | 变更内容说明 |
| :---: | :--- | :--- |
| 修改 | [configs/deploy.yaml](../../configs/deploy.yaml) | Play 5b 控制面去污点任务补齐 `--kubeconfig=/etc/kubernetes/admin.conf`；Play 6 挂载可选 `addon-metrics-server` 角色 |
| 修改 | [configs/roles/addon-nodelocaldns/tasks/main.yaml](../../configs/roles/addon-nodelocaldns/tasks/main.yaml) | `kubectl apply` 显式携带 `--kubeconfig=/etc/kubernetes/admin.conf` |
| 修改 | [configs/roles/addon-openebs/tasks/main.yaml](../../configs/roles/addon-openebs/tasks/main.yaml) | `kubectl apply` 显式携带 `--kubeconfig=/etc/kubernetes/admin.conf` |
| 修改 | [configs/templates/local-volume.yaml.gtmpl](../../configs/templates/local-volume.yaml.gtmpl) | 剥离 `secrets`/`pods/exec`/`nodes/proxy`/`*` 通配特权，参数化 `openebs_reclaim_policy` 并默认增配 `local-retain` StorageClass |
| 新建 | `configs/roles/addon-metrics-server/defaults/main.yaml` | 声明 `metrics_server_kubelet_insecure_tls: true` 默认参数 |
| 新建 | `configs/roles/addon-metrics-server/tasks/main.yaml` | 渲染 `/etc/kubernetes/addons/metrics-server.yaml` 并以 `--kubeconfig=/etc/kubernetes/admin.conf` 下发 |
| 新建 | `configs/templates/metrics-server.yaml.gtmpl` | 离线渲染 ServiceAccount、RBAC、Service、Deployment 与 `v1beta1.metrics.k8s.io` `APIService` |
| 修改 | [configs/inventory.yaml](../../configs/inventory.yaml) | 新增 `openebs_reclaim_policy: "Delete"`、`openebs_create_retain_sc: true`、`metrics_server_version: "v0.8.1"` 与 `addons.metrics_server: false` |
| 修改 | [configs/images.yaml](../../configs/images.yaml) | 当 `addons.metrics_server` 启用时自动纳入 `registry.k8s.io/metrics-server/metrics-server` 离线镜像同步条目 |

---

## 2. 关键模块详细技术规格

### 2.1 全仓 `kubectl` 显式 `--kubeconfig` 自包含规范（BUG-05）

全仓 Playbook 与 Role 中所有在控制面执行的 `kubectl` 命令统一显式传入 `--kubeconfig=/etc/kubernetes/admin.conf`，彻底解除对 `/root/.kube/config` 预先存在的隐式依赖，确保单独运行 `rtkk run configs/deploy.yaml --tags addons` 或 `su`/`sudo` 非标准 `HOME` 场景 100% 自包含：

1. [configs/roles/addon-nodelocaldns/tasks/main.yaml](../../configs/roles/addon-nodelocaldns/tasks/main.yaml)：`kubectl --kubeconfig=/etc/kubernetes/admin.conf apply -f /etc/kubernetes/addons/nodelocaldns.yaml`
2. [configs/roles/addon-openebs/tasks/main.yaml](../../configs/roles/addon-openebs/tasks/main.yaml)：`kubectl --kubeconfig=/etc/kubernetes/admin.conf apply -f /etc/kubernetes/addons/local-volume.yaml`
3. [configs/deploy.yaml](../../configs/deploy.yaml) Play 5b：`kubectl --kubeconfig=/etc/kubernetes/admin.conf taint nodes --all node-role.kubernetes.io/control-plane- || true`

### 2.2 OpenEBS LocalPV 最小权限 RBAC 与双回收策略（GAP-07）

1. **`ClusterRole/openebs-maya-operator` 权限边界收敛**：
   - **彻底移除**：`secrets`、`pods/exec`、`nodes/proxy`、`deployments`、`deployments/finalizers`、`daemonsets`、`statefulsets`、`replicasets`、`replicationcontrollers`、`jobs`、`cronjobs`、`customresourcedefinitions`、`certificatesigningrequests`、`ingresses`、HPA/VPA/PDB、`resourcequotas`、`limitranges` 以及任何 `apiGroups: ["*"]` / `verbs: ["*"]` 通配符。
   - **精确保留**（支撑 `init-pvc-*`/`cleanup-pvc-*` Helper Pod 启停与 `sig-storage` 选主）：
     ```yaml
     rules:
       - apiGroups: [""]
         resources: ["nodes"]
         verbs: ["get", "list", "watch"]
       - apiGroups: [""]
         resources: ["pods"]
         verbs: ["get", "list", "watch", "create", "delete", "update", "patch"]
       - apiGroups: [""]
         resources: ["pods/log"]
         verbs: ["get", "list"]
       - apiGroups: [""]
         resources: ["events"]
         verbs: ["list", "watch", "create", "update", "patch"]
       - apiGroups: [""]
         resources: ["endpoints", "configmaps"]
         verbs: ["get", "list", "watch", "create", "update", "patch"]
       - apiGroups: [""]
         resources: ["persistentvolumes", "persistentvolumeclaims"]
         verbs: ["get", "list", "watch", "create", "delete", "update", "patch"]
       - apiGroups: ["storage.k8s.io"]
         resources: ["storageclasses"]
         verbs: ["get", "list", "watch"]
       - apiGroups: ["coordination.k8s.io"]
         resources: ["leases"]
         verbs: ["get", "list", "watch", "create", "delete", "update", "patch"]
     ```
2. **StorageClass 双策略供给**：
   - 默认类 `local`（`storageclass.kubernetes.io/is-default-class: "true"`，`reclaimPolicy: {{ default "Delete" .openebs_reclaim_policy }}`，`BasePath: {{ default "/var/openebs/local" .openebs_base_path }}`）；
   - 当 `openebs_create_retain_sc` 非 `"false"`（默认 `true`）时，同文件追加非默认类 `local-retain`（`reclaimPolicy: Retain`，`volumeBindingMode: WaitForFirstConsumer`），供数据库与有状态工作负载防误删挂载。

### 2.3 可选离线 `addon-metrics-server` 规格（GAP-07）

1. **离线镜像联动**（[configs/images.yaml](../../configs/images.yaml)）：
   ```gotemplate
   {{- if and .addons (ne (printf "%v" (default false .addons.metrics_server)) "false") }}
     - name: metrics-server
       source: "registry.k8s.io/metrics-server/metrics-server:{{ default "v0.8.1" .metrics_server_version }}"
       target: "{{ .registry.url }}/metrics-server:{{ default "v0.8.1" .metrics_server_version }}"
   {{- end }}
   ```
   默认 `addons.metrics_server: false` 时不改变存量 12 项核心离线镜像列表，保证既有离线制品缓存与 `step05.sh` 零回归；开启后自动纳入 `rtkk pull-images`、`push-images`、`sync-images` 与 `/api/v1/artifacts/status` 盘点闭环。
2. **`configs/templates/metrics-server.yaml.gtmpl` 核心配置**：
   - 镜像固定引用私库 `"{{ .registry.url }}/metrics-server:{{ default "v0.8.1" .metrics_server_version }}"`，`imagePullPolicy: IfNotPresent`；
   - 多节点集群自动设为 `2` 副本并注入 `topologySpreadConstraints`（单节点集群自动降为 `1` 副本）；
   - 容器参数：`--cert-dir=/tmp`、`--secure-port=10250`、`--kubelet-preferred-address-types=InternalIP,ExternalIP,Hostname`、`--kubelet-use-node-status-port`、`--metric-resolution=15s`，并在 `metrics_server_kubelet_insecure_tls` 默认 `true` 时附加 `--kubelet-insecure-tls`（兼容 `kubeadm` 默认自签 Kubelet 10250 服务端证书）；
   - 安全上下文收敛：`allowPrivilegeEscalation: false`、`readOnlyRootFilesystem: true`、`runAsNonRoot: true`、`runAsUser: 1000`、`capabilities.drop: ["ALL"]`。
3. **`kubeadm-config.yaml.gtmpl` 聚合路由兼容**：
   - `ClusterConfiguration.apiServer.extraArgs` 增加 `enable-aggregator-routing: "true"`，确保控制面 `kube-apiserver` 访问 `v1beta1.metrics.k8s.io` 聚合服务时直接路由至 Pod Endpoint IP，在任意 CNI 模式下均无跨命名空间 Service VIP 阻断。

---

## 3. 对抗审查要点（Verifier & RedTeam Checklist）

1. **RBAC 零高危权限断言**：单测反序列化 `local-volume.yaml.gtmpl` 渲染出的 `ClusterRole`，逐条断言所有 `rules` 中不包含 `"*"`、`secrets`、`pods/exec`、`nodes/proxy`、`customresourcedefinitions`。
2. **全仓 `kubectl` 扫描断言**：单测遍历编译后的 `deploy.yaml`（含全部展开 Role 任务），断言每一条含 `kubectl ` 的 `shell` / `command` 字符串均显式包含 `--kubeconfig=/etc/kubernetes/admin.conf`。
