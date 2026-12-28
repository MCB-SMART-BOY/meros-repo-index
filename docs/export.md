# 把查询依据交给另一个工具

[读取已有快照](usage.md#读取已有快照) · [关系的含义](model.md) · [写入失败](diagnostics.md)

需要别人复查一条规范对应的测试时，可以把实体、事实和关系导出为 JSON。若对方要继续用 `meros-repo-index` 查询或合并，请保留原始 CSR。工具不提供 JSON 导入命令。

## 导出一个新文件

在有 `index.csr` 的目录运行。可以接着[首页示例](../README.md#在空目录复现)或[改上限的教程](tutorial.md)做。这里只读快照，不需要 Cargo 工作树。

```sh
out=$(mktemp -d) || exit 1
meros-repo-index export-json --state index.csr --out "$out/index.json"
```

屏幕上是以 `exported` 开头的回执，完整 JSON 在 `"$out/index.json"`。父目录必须存在。重复使用同一个输出文件名会替换先前内容。导出拒绝覆盖输入快照，Unix 上也会检查硬链接。

## 让脚本找出测试和检查

下面的可选示例用 Python 3 读取刚才的文件。它先找引用 `batch` 的测试目标，再找选中该目标的检查。通过角色名取值，可以避开绑定顺序的影响。

```sh
python3 - "$out/index.json" <<'PY'
import json, sys

with open(sys.argv[1], encoding="utf-8") as f:
    data = json.load(f)
assert data["format"] == "meros-repo-index-export-v1"
edges = data["relations"]
tests = {
    edge["roles"]["test"][0]
    for edge in edges
    if edge["schema"] == "index.validates"
    and "spec:batch" in edge["roles"]["spec"]
}
for edge in edges:
    if edge["schema"] == "index.checked_by":
        target = edge["roles"]["target"][0]
        if target in tests:
            print(target, edge["roles"]["check"][0])
PY
```

首页示例输出一行。

```text
target.test:trace check:verify
```

## JSON v1 字段

根对象的 `format` 是 `meros-repo-index-export-v1`，另有 `store_id`、`revision` 和三个数组。

| 数组 | 字段 | 用途 |
| --- | --- | --- |
| `entities` | `id`、`kind`、`name`、`path` | 从类型和名称找到路径 |
| `facts` | `id`、`subject`、`kind`、`value` | 读取包版本或规范标题 |
| `relations` | `id`、`schema`、`provenance`、`bindings`、`roles`、`lineage` | 确认角色绑定、来源与推导依据 |

`bindings` 保留存储顺序，每个绑定给出 `role`、`target_id`、`target`。`roles` 按角色列出端点标签。`lineage` 记录推导规则、方向、输入关系编号和产生时的修订号，无推导依据时为 `null`。

导出只涵盖[工具管理的四种关系](reference.md#匹配规则)。在同一份导出内按编号关联记录，跨快照比较时按[业务键](model.md#为什么合并时不能照抄编号)查找。文件可能包含路径、名称、检查名和事实值，分享给他人或 Agent 前请先检查内容。
