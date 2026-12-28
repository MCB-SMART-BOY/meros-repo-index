# 命令与匹配规则

[安装](../README.md#安装) · [建档和查询](usage.md) · [诊断字段](diagnostics.md) · [JSON 格式](export.md)

## 命令行

```text
meros-repo-index [--diagnostic-format=json] <子命令及参数>
meros-repo-index --help
meros-repo-index --version
```

| 子命令及参数 | 输入和结果 |
| --- | --- |
| `update --state <文件> [--repo <目录>]` | 扫描工作树，新建或更新快照。原件有损坏时先保留原件，另名重建 |
| `check --state <文件> [--repo <目录>]` | 比较已有快照与工作树，不写快照 |
| `query --state <文件> <查询>` | 读取已有快照，结果写到标准输出 |
| `export-json --state <文件> --out <文件>` | [导出数据](export.md)，替换指定的输出文件，拒绝覆盖输入 |
| `merge <左档> <右档> --out <新文件>` | [合并观察](snapshots.md#合并同一工作区的两份观察)，只接受新目标 |

`--repo` 默认取当前目录。扫描时需要[任务清单](usage.md#没有任务清单时)。相对路径从运行命令的目录解析。选项不能重复，参数须是有效的 UTF-8。全局 `--diagnostic-format=json` 位于子命令前，只改变诊断格式。成功退出 0。退出 1 可能是比较发现差异、操作失败或输出回执失败，见[处理结果](diagnostics.md#先看操作结果)。

## 查询

| 查询 | 返回内容 |
| --- | --- |
| `summary` | Store 身份、修订号、实体及关系分类计数、事实总数 |
| `coverage` | 每份规范的标题、引用它的测试入口，以及显式选中该目标的检查 |
| `checks` | 按任务列出命中的目标。没有命中目标的任务单列 |
| `entities [类型]` | 每行依次给出本档编号、类型、名称和相对路径。类型精确匹配 |
| `relations <关系名>` | 角色、端点、来源和推导依据。关系名需在快照中声明 |

在[首页示例目录](../README.md#在空目录复现)可以从测试名继续查到文件和关系。

```sh
meros-repo-index query --state index.csr entities target.test
meros-repo-index query --state index.csr relations index.validates
meros-repo-index query --state index.csr relations index.depends_on
```

第一条找到 `tests/trace.rs`。第二条中有 `test=target.test:trace` 和 `spec=spec:batch`。示例只有一个包，第三条显示 `(no relations)`，退出 0。

`(no entities)` 表示类型筛选无匹配。`coverage` 里的 `(no specs)`、`(no validating tests)` 和 `checks: (none)` 分别表示缺少规范、没找到引用它的测试入口、没有匹配的检查。查询未声明的关系会退出 1，诊断码为 `repo_index.unknown_schema`。

## 匹配规则

[扫描器](../src/scan.rs) 调用 `cargo metadata --no-deps --format-version 1`，读取工作区成员和目标。列举规范、模块和 `.agents/` 下的文件时，在 Git 工作树中取已跟踪及未被忽略的新文件，跳过已删除的文件和根目录的 `.meros/`。根目录中有 `.git` 时，Git 列举失败会中止扫描。独立源码归档按目录遍历，跳过 `.git`、`target` 和 `.meros`。

Git 的忽略规则只影响上面的文件列举。比如把未跟踪的 `specs/batch.md`、`tests/trace.rs` 和 `xtask/tasks.toml` 一起忽略，规范不会进入索引，但扫描器仍直接读取任务表，也会读取 Cargo 发现的 `trace` 测试入口。因此 `checks` 仍可能列出 `verify -> target.test:trace`，而 `coverage` 里看不到 `batch`。

| 关系 | 具名角色 | 记录依据 |
| --- | --- | --- |
| `index.contains` | `container` → `contained` | 包包含的 Cargo 目标和包内 `src/` 下的 Rust 文件 |
| `index.validates` | `test` → `spec` | 测试入口文本提到规范 |
| `index.checked_by` | `check` → `target` | 检查参数显式选中目标 |
| `index.depends_on` | `dependent` → `dependency` | 工作区成员之间的依赖和由此推导的间接依赖 |

### 包与目标

实体类型包括 `package`、`module`、`target.lib`、`target.test` 和 `target.example`。目标按类型和名称识别。同类型同名目标对应不同路径时会报告 `entity_conflict`。依赖按工作区包名匹配，包含开发依赖。`.agents/` 下的文件另记为 `agent_file`。

### 规范与测试

`spec` 来自根目录 `specs/` 直属的 `.md` 文件，名称取文件名去掉扩展名。标题取首个非空的 `# ` 一级标题，缺失时用名称。扫描器在 `target.test` 入口文本中查找规范名或 `specs/规范名`。紧邻的 ASCII 字母、数字、下划线和连字符会被视为同一词的一部分。注释也可能命中。

### 检查任务

检查名来自任务表的键，例如 `[tasks.verify]` 中的 `verify`。扫描器根据 `argv` 中的 `--test`、`--example` 和 `--lib` 选中对应类型的目标。可以重复使用 `-p` 或 `--package` 按名称限定包，遇到 `--` 停止解析，不展开通配符。

匹配只看参数，不执行任务，也不验证程序实际会不会运行测试。例如 `argv = ["echo", "--test", "trace"]` 也能匹配已有的 `trace` 测试目标。

想了解为何不能据此推断测试已通过，以及重建后如何识别同一条关系，见[索引的证据与边界](model.md)。
