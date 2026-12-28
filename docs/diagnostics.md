# 诊断与恢复

[任务清单缺失的处理方法](usage.md#没有任务清单时) · [命令参考](reference.md) · [错误码速查](#错误码速查)

## 先看操作结果

以下命令需要一份已有的快照和对应的工作树。在[首页示例目录](../README.md#在空目录复现)运行，尚未改动时应在标准输出看到 `ok store=`。想复现正常差异，请按[改上限的教程](tutorial.md)操作。

```sh
meros-repo-index --diagnostic-format=json check --state index.csr
```

将 `--diagnostic-format=json` 放在子命令**之前**。成功时标准输出格式不变。失败时退出 1，标准错误写一行 JSON。默认文本模式下，`check` 发现差异时会在标准输出写 `drift:` 行，也退出 1。空查询结果退出 0。

脚本应分别收集标准输出、标准错误和退出码，按 `outcome` 与 `code` 判断。不要依赖字段顺序或英文文案。写入标准输出本身失败时可能已输出部分内容，应丢弃不完整的回执。

| `outcome` | 含义和处置 |
| --- | --- |
| `different` | `repo_index.drift` 表示当前工作树与快照有差异，`count` 是差异条数。先核对检出和预期变更 |
| `failed` | 操作失败。结合 `stage`、`role` 和下表排查原因 |
| `unknown` | 替换或创建目标时无法确认结果。暂停写入，核对目标文件，避免自动重试 |
| `saved` | 结果已经保存。输出回执失败仍退出 1，单独的临时文件清理告警退出 0 |

`update` 已保存但回执失败时，`changed=true` 表示本次实际创建或替换了快照，`false` 表示已有档案无需改写。正常回执中的 `changed` 表示记录是否变动，因此空工作区首次建档的正常回执可能显示 `changed=false`。

`operation` 标明子命令，无法识别时为 `cli`。`stage` 是发生问题的步骤，`action` 给出处置建议。`role` 可以是 `state`、`repo`、`left`、`right` 或 `out`。可选的 `query` 标明已识别的查询种类，`schema_role` 标明关系模型要求的角色。主错误伴随临时文件清理失败时，会另有 `warning` 字段。

诊断不回显参数值、文件名、业务键、原始异常和载荷。成功的查询、回执、导出仍可能包含项目数据。若缺失有效诊断、进程中断或遇到未知结果，先核对实际文件，勿假定可以安全重试。

## 复现两份快照冲突

在[首页示例目录](../README.md#在空目录复现)中运行。下列命令在新目录中复制示例，仅修改副本的包版本。

```sh
trial=$(mktemp -d) || exit 1
cp -R src tests specs xtask "$trial/"
sed 's/0\.1\.0/0.2.0/' Cargo.toml > "$trial/Cargo.toml"
meros-repo-index update --repo "$trial" --state "$trial/right.csr"
meros-repo-index --diagnostic-format=json merge index.csr "$trial/right.csr" --out "$trial/combined.csr"
```

合并退出 1，不创建 `combined.csr`。`right` 表示在读到右侧时发现冲突，仍需复核双方。

```json
{"action":"compare_inputs","code":"repo_index.fact_conflict","operation":"merge","outcome":"failed","role":"right","stage":"merge"}
```

## 复现损坏与恢复

在[首页示例目录](../README.md#在空目录复现)中操作，以下步骤可独立运行。只创建一个独立的单字节文件。

```sh
trial=$(mktemp -d) || exit 1
printf x > "$trial/cut.csr"
meros-repo-index --diagnostic-format=json query --state "$trial/cut.csr" summary
```

```json
{"action":"restore_or_rebuild","code":"repo_index.state_truncated","operation":"query","outcome":"failed","query":"summary","role":"state","stage":"recover"}
```

保留损坏文件。若有备份，先在副本上核对 `summary` 和 `check`。若能取得对应源码，可另名重建并验证。

```sh
meros-repo-index update --state "$trial/rebuilt.csr"
meros-repo-index check --state "$trial/rebuilt.csr"
```

最后一条检查应退出 0，输出以 `ok store=` 开头。新档来自当前工作树，不能恢复已经从源码中消失的记录。

## 错误码速查

表中省略共同前缀 `repo_index.`。以 `stage` 区分扫描和合并，`role` 标记出错位置。查询名、参数数量和空值在读档前检查。带参数的 `relations` 需要先读档才能核对关系名。

| `code` 后缀 | 如何处理 |
| --- | --- |
| `usage` | 对照[命令](reference.md)检查子命令、参数和选项位置 |
| `drift` | 复核差异，确认接受当前检出后再刷新 |
| `repository`、`outside_repository`、`cargo_metadata`、`git_files` | 核对根目录、路径、Git 和 `cargo metadata --no-deps --format-version 1` 的结果 |
| `task_registry`、`task_arguments` | 先[检查任务清单](usage.md#没有任务清单时)，再检查每条任务的字符串数组 `argv` |
| `spec`、`test_source` | 检查规范及测试入口是否可读且为 UTF-8 |
| `state_missing`、`state_read` | 检查文件名、目录和读取权限。新建索引使用 `update` |
| `state_version`、`state_identity` | 确认读档工具支持该版本，文件来自本工具 |
| `state_truncated`、`state_invalid` | 保留原件，恢复备份或另名重建 |
| `schema_mismatch`、`schema_roles`、`schema_target`、`schema_multiplicity`、`schema_algebra`、`schema_direction` | 检查快照的模型、角色、端点类型、数量、传递规则与方向 |
| `unsupported_scope`、`unobserved_entity`、`unobserved_fact` | 保留扩展快照，在新文件上建立标准索引 |
| `relation_scan`、`invalid_relation`、`invalid_lineage` | 分别检查关系扫描、单条关系和推导依据。保留原件，验证备份 |
| `duplicate_entity`、`duplicate_fact` | 在对应检出上用 `update` 修复副本，再检查和合并 |
| `entity_conflict`、`fact_conflict`、`provenance_conflict` | 扫描时核对项目中的名称和路径。合并时比较两份输入的路径、事实值和来源 |
| `unknown_schema` | 检查关系名，参考[四种关系](reference.md#匹配规则) |
| `missing_entity`、`store`、`encode` | 检查实体引用与索引，保留可复现的输入，另名重建进行对照 |
| `output_alias`、`output_exists` | 选择新输出路径，避免覆盖输入或已有文件 |
| `stage_output` | 确认父目录已存在、可写、有足够可用空间 |
| `publish` | 先检查目标是否出现或变化。用 `query --state <文件> summary` 读取 CSR，有对应工作区时再运行 `check`，对导出验证完整 JSON。合并目标还需要文件系统支持硬链接 |
| `stdout` | 检查管道或输出文件。若已保存，直接读取目标核对 |
| `cleanup` | 检查临时文件，核实目标内容和临时文件归属后再清理 |
