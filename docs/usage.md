# 扫描、查询和导出

[快速开始](../README.md) · [合并与升级](snapshots.md) · [排错](diagnostics.md)

## 准备工作区

在 Cargo 工作区根目录确认有 `Cargo.toml` 和 `xtask/tasks.toml`。普通 Cargo 项目也可以使用，扫描器只要求任务清单，无需额外编写 xtask 程序。没有检查任务时，清单只需一行 `[tasks]`。

有任务时，每个 `[tasks.NAME]` 提供一个非空的字符串数组 `argv`，第一项是非空白的程序名。例如有 `trace` 集成测试的项目可以这样写。

```toml
[tasks.verify]
argv = ["cargo", "test", "--test", "trace"]
```

在工作区根执行以下命令。若从别处调用，给 `update` 和 `check` 增加 `--repo <工作区根目录>`。`--state` 和 `--out` 的相对路径始终相对于调用目录。

```sh
meros-repo-index update --state index.csr
meros-repo-index check --state index.csr
meros-repo-index query --state index.csr summary
```

`update` 可新建快照，也可将已有快照同步到当前工作树。`check` 仅读取快照和当前工作树。切换分支后先运行 `check`，确认差异符合预期再运行 `update`。只在已经保存的快照上做查询、导出或合并时，可以离开原仓库。

## 选择查询

下面的命令可直接接着[示例](../README.md)运行。

```sh
meros-repo-index query --state index.csr coverage
meros-repo-index query --state index.csr checks
meros-repo-index query --state index.csr entities
meros-repo-index query --state index.csr entities package
meros-repo-index query --state index.csr relations index.depends_on
```

| 查询 | 如何解读 |
| --- | --- |
| `summary` | Store 身份、修订号、按类型统计的实体和关系，以及事实总数 |
| `coverage` | 从规范看引用它的测试入口，再看哪些检查显式选中该测试 |
| `checks` | 从检查命令看选中的目标，未匹配的命令单列 |
| `entities [类型]` | 每行依次给出本档编号、类型、名称和相对路径。类型按字面精确匹配 |
| `relations <关系名>` | 显示关系的角色、端点、来源，以及推导结果的依据 |

示例只有一个包，查询 `index.depends_on` 会得到 `(no relations)`，退出码 0。类型筛选没有匹配项时返回 `(no entities)`。`coverage` 里的 `(no specs)`、`(no validating tests)` 和 `checks: (none)` 也表示未找到匹配。查询未声明的关系会退出 1，诊断码为 `repo_index.unknown_schema`。

## 匹配规则

[扫描器](../src/scan.rs) 通过 `cargo metadata --no-deps` 读取包和目标，再从文件中提取信息。

| 关系 | 角色 | 依据 |
| --- | --- | --- |
| `index.contains` | `container` → `contained` | Cargo 包下的目标和 `src/` 下的 Rust 文件 |
| `index.validates` | `test` → `spec` | Cargo 测试入口源码中提到规范名或路径。注释也能命中 |
| `index.checked_by` | `check` → `target` | 任务参数显式选中的测试、示例或库 |
| `index.depends_on` | `dependent` → `dependency` | 工作区成员之间的直接依赖和推导出的间接依赖，含开发依赖 |

- 规范取根目录 `specs/` 直属的 `.md` 文件，名称取文件名去掉扩展名，标题取首个非空的一级标题，缺失时用名称。实体类型还包括 `package`、`module`、`target.lib`、`target.test`、`target.example` 等 Cargo 目标、`spec`、`check` 和 `.agents/` 下的 `agent_file`。
- 命令只识别 `--test`、`--example` 和 `--lib`。可以重复使用 `-p` 或 `--package` 按名称限定包，遇到 `--` 停止解析。不会展开通配符。仅写 `cargo test` 的任务可能没有匹配目标。
- 目标按类型和名称识别。多个包有同名同类目标但路径不同，会产生 `entity_conflict`。查看清单中的测试或示例目标名，改用可区分的名称。
- 在 Git 工作树中取已跟踪和未被忽略的新文件，跳过已删除文件和根目录的 `.meros/`。有 `.git` 时列举失败会中止。独立源码归档按目录遍历，跳过 `.git`、`target` 和 `.meros`。

## 交给其他工具

```sh
meros-repo-index export-json --state index.csr --out index.json
```

选择单独的输出文件。重复导出会替换已有的 JSON。格式为 `meros-repo-index-export-v1`，根对象含 `format`、`store_id`、`revision` 和三个数组。

- `entities` 给出 `id`、`kind`、`name`、`path`。
- `facts` 给出 `id`、`subject`、`kind`、`value`，例如包的版本、规范的标题。
- `relations` 给出 `id`、`schema` 和 `provenance`。`bindings` 按存储顺序给出 `role`、`target_id`、`target`，`roles` 按角色汇总端点。`lineage` 记录推导规则、输入关系编号和产生时的修订号，无推导依据时为 `null`。

编号只在本份快照内有效。跨快照比较时，用实体的类型与名称、事实的主体与属性，以及关系的名称与具名端点。导出只覆盖工具管理的模型，保留原始 CSR 才能恢复快照。

让 Agent 排查改动时，可先让它对同一份快照运行 `query` 和 `check`，列出建议运行的测试及依据。由你确认应验证的范围、是否采纳当前变更，再执行测试与刷新。机器判断失败请读取[单行 JSON 诊断](diagnostics.md)，不要解析查询文案。
