# 给自己的 Cargo 项目建档

[安装](../README.md#安装) · [命令与匹配规则](reference.md) · [排错](diagnostics.md)

进入你要扫描的工作区根目录。先确认 Cargo 能在这里读取 `Cargo.toml`。如果根目录已有 `xtask/tasks.toml`，直接[核对任务定义](#怎样选中一个测试)，保留原有配置。如果你只想查询别人交给你的 `.csr`，跳到[读取已有快照](#读取已有快照)。

## 没有任务清单时

新建的 Cargo 包通常没有 `xtask/tasks.toml`。有一个名为 `xtask` 的包也不能代替这份文件。第一次使用时，可以用下面的独立练习确认行为。它只操作一个临时目录。

```sh
lab=$(mktemp -d) && cd "$lab" || exit 1
cargo +stable new --quiet --lib --vcs none plain
meros-repo-index --diagnostic-format=json update --repo plain --state plain.csr
```

最后一条命令预期退出 1，未生成 `plain.csr`。标准错误里能看到以下字段。

```json
{"action":"check_repository","code":"repo_index.task_registry","operation":"update","outcome":"failed","role":"repo","stage":"scan"}
```

在同一目录继续。新建的清单只写一行 `[tasks]`，表示还没有登记检查命令。

```sh
mkdir plain/xtask
printf '[tasks]\n' > plain/xtask/tasks.toml
meros-repo-index update --repo plain --state plain.csr
meros-repo-index check --repo plain --state plain.csr
meros-repo-index query --state plain.csr coverage
```

`check` 返回 0，输出以 `ok store=` 开头。新包也没有 `specs/*.md`，所以 `coverage` 显示 `(no specs)`，同样返回 0。这里的 `plain.csr` 保存在 `plain/` 外面。`--repo` 只指定待扫目录，`--state` 和 `--out` 的相对路径都从调用目录算起。

回到自己的工作区根目录，**只在文件不存在时**新建 `xtask/tasks.toml`，写入 `[tasks]` 即可。已有文件也报 `task_registry` 时，检查文件能否读取、TOML 能否解析，以及 `tasks` 是否为表。若没有权限添加清单，可在源码副本里试用。

## 怎样选中一个测试

假设项目中有 `tests/trace.rs`，平时用 `cargo test --test trace` 检查它。可以在清单里登记这条命令。若已有同名条目，先核对现有定义，避免重复定义。

```toml
[tasks.verify]
argv = ["cargo", "test", "--test", "trace"]
```

`argv` 必须是非空字符串数组，第一项程序名不能只含空白。只写 `cargo test` 时，索引知道任务名，却无法据此指向某个测试。若想再从规范追到这个测试，需让测试入口源码提到实际对应的规范名或路径，例如 `specs/batch.md`。见[首页完整示例](../README.md#在空目录复现)。

## 首次建档

以下命令从自己的工作区根目录执行。每次练习都使用新目录，避免改动已有快照。

```sh
review=$(mktemp -d) || exit 1
meros-repo-index update --state "$review/index.csr"
meros-repo-index check --state "$review/index.csr"
meros-repo-index query --state "$review/index.csr" checks
```

若已登记上述任务，且 Cargo 确实列出 `trace` 测试目标，会看到 `verify -> target.test:trace`。只有空任务表时，两组检查都显示 `(none)`。任务列在 `checks without targets` 下时，按[选中规则](reference.md#匹配规则)核对包名和目标名。

临时目录适合试用。长期使用时，请为各工作区选用不同的持久路径，保存时另记仓库、版本和未提交的变更。已有快照在下一次 `update` 时会同步到当前检出。

## 读取已有快照

以下命令在存有 `index.csr` 的目录执行，例如[首页示例](../README.md#在空目录复现)所在的目录。若用了上一步的临时目录，将 `index.csr` 换成 `"$review/index.csr"`。只读查询无需原工作树。

```sh
meros-repo-index query --state index.csr summary
meros-repo-index query --state index.csr coverage
meros-repo-index query --state index.csr checks
```

要核对快照是否仍适用，请先找回对应工作树，再从其根目录运行 `check`。首次建档用 `update`，直接对不存在的文件运行 `check` 会得到 `repo_index.state_missing`。发现差异后先核对检出，再决定是否[更新副本](snapshots.md#用副本升级)。只需提供给脚本分析时，可[另存 JSON](export.md)。
