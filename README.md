# meros-repo-index

一个给 Rust 工作区使用的本地索引工具。它能回答「哪些测试源码提到这份规范」「哪些工程检查会选中这个测试目标」「改动包依赖后，哪些间接依赖发生了变化」。

**先运行一次 `update`，之后可直接查询保存的快照。** 索引使用 [Meros](https://github.com/MCB-SMART-BOY/meros) 的内存 Store 和 CSR v1 快照。运行查询无需启动服务。

## 用 Meros 仓库试一次

准备稳定版 Rust、Cargo 和 Git。在一个空目录运行以下命令。示例固定 Meros 源码版本，便于复核结果。

```sh
cargo install meros-repo-index --version '=0.2.3' --locked
git clone --depth 1 --branch v0.4.0 https://github.com/MCB-SMART-BOY/meros.git
meros-repo-index update --repo meros --state index.csr
meros-repo-index check --repo meros --state index.csr
meros-repo-index query --state index.csr coverage
```

第一次建档后，`check` 输出如下。

```text
ok store=meros-repo-index-v1 revision=8 entities=230 facts=14 relations=105
```

在 `coverage` 输出中，`spec object-model` 下的 `test release_metadata` 可以追到 `checks: release-metadata`。这里只能看到源码引用和检查命令的对应关系。测试是否执行、是否通过，需要另外查看运行记录。

## 读写索引

| 想做什么 | 命令 |
| --- | --- |
| 统计包、目标、模块、规范和关系 | `meros-repo-index query --state index.csr summary` |
| 查看每个检查选中的目标 | `meros-repo-index query --state index.csr checks` |
| 列出工作区成员 | `meros-repo-index query --state index.csr entities package` |
| 区分直接依赖和推导出的间接依赖 | `meros-repo-index query --state index.csr relations index.depends_on` |
| 导出带编号、角色、来源和推导依据的 JSON | `meros-repo-index export-json --state index.csr --out index.json` |

切换分支或修改文件后，先运行 `check`。发现差异时，程序输出 `drift:` 行并以状态码 1 退出。确认要同步后，再运行相同的 `update`。只修改规范标题时，规范、标题和指向规范的关系都保留原编号。输入没有变化时修订号不变。读取或解析失败也会返回 1，具体原因见标准错误。

每份工作区使用单独的状态文件，同一时间只让一个进程写入。导出 JSON 时另选文件名。重要快照请另存备份，遇到截断文件时可恢复备份，或指定新文件重新建档。

## 合并同一工作区的两份观察

两次局部扫描分别保存在 `left.csr` 和 `right.csr` 时，可以合并它们，找出跨两份索引才能推导出的依赖。输出目录须存在，目标文件须为新文件。

```sh
meros-repo-index merge left.csr right.csr --out combined.csr
meros-repo-index query --state combined.csr relations index.depends_on
meros-repo-index check --repo meros --state combined.csr
```

**先确认两份快照来自同一工作区，且你想保留两边的观察。** CSR v1 的 Store 身份是固定的，不能据此判断仓库来源。合并取并集，某条记录只在一边出现也会保留。如果一个分支删除了依赖，另一个分支仍有记录，合并结果仍会包含它。想让索引反映当前检出时，用 `update` 同步。

| 合并对象 | 如何识别同一项 | 哪些情况会中止 |
| --- | --- | --- |
| 实体 | 类型、名称 | 同键的相对路径不同 |
| 事实 | 主体、属性 | 同键的值不同，例如包版本不同 |
| 直接关系 | 关系名、每个具名角色绑定的实体键 | 同一关系的来源标记不同 |

合并计算的是观察集合。同一份或不同输入中的平行直接关系，只要角色、端点和来源标记相同，合并后就保留一条。需要区分每次记录时，请保留原始存档并分别查询。工具在各自快照中查找实体键，再在新 Store 中重建引用并重新推导间接依赖。若一边只推导出间接依赖，另一边直接观察到同一依赖，合并后只保留直接记录。单份输入含重复实体键或事实键时，请先核对 `check` 输出，在对应的检出上对副本执行 `update` 修复。扩展关系、Scope 和来源并非 `observed` 的实体或事实超出合并范围。冲突时不会创建输出，也不会修改输入。合并先写同目录的临时文件，完成后通过硬链接创建目标文件。请使用支持硬链接的文件系统，目标名必须尚未使用。

## 输入范围

- `update` 和 `check` 需要工作区根目录的 `Cargo.toml` 和 `xtask/tasks.toml`。省略 `--repo` 时使用当前目录。任务清单采用 [Meros 的格式](https://github.com/MCB-SMART-BOY/meros/blob/v0.4.0/xtask/tasks.toml)，每个 `[tasks.NAME]` 需提供字符串数组 `argv`。
- [扫描器](src/scan.rs) 调用 `cargo metadata --no-deps`，只连接工作区成员之间的依赖，包含开发依赖。按工作区中的包名和目标类型、名称匹配。相同类型和名称的目标指向不同路径时会报告冲突。
- 规范来自 `specs/` 直属的 Markdown 文件。按 Cargo 测试目标入口源码中的规范文件名或名称查找引用，注释也可能命中。检查命令识别显式的 `--test`、`--example` 和 `--lib` 等选项，不会执行这些命令。

## 升级已有索引

当前源码使用 crates.io 的 `meros 0.4.5`。已发布的 0.2.3 使用 `meros 0.4.4`。两者都可以直接读取 0.1.0 到 0.2.2 的 CSR v1 存档。Store 身份仍为 `meros-repo-index-v1`，JSON 格式仍为 `meros-repo-index-export-v1`。升级时先复制原存档，对副本运行 `query` 和 `check`。

- 遇到重复的实体或事实，`check` 报告重复次数。`update` 保留该键最早的编号，修复指向重复实体的关系。导出时能看到同一对端点上的每条关系，绑定顺序与存档一致。
- 恢复存档时先检查四种关系的声明，即使没有记录也会检查。每种关系有两个指定角色，各自必须绑定一个实体。例如 `index.validates` 需要 `test` 和 `spec`。只有 `index.depends_on` 声明从 `dependent` 到 `dependency` 的传递规则，缺少或颠倒该规则会导致拒绝读取。`update` 遇到这类错误时保留原文件，可从备份恢复，或另选文件名重建。

### 如何核对增量更新

[索引模型](src/model.rs) 通过一个 `Model<BoundStore>` 声明两种载荷、快照编解码器、四种关系和依赖传递规则。新建用 `bound`，保存用 `export`，恢复用 `recover`。合并时对每份快照调用 `Objects::index_by` 重建双向目录。更新时允许修复旧存档的重复键，选定保留的编号后再写入关系，同一事务跳过未变化的实体和事实。

**原样恢复保留局部编号，重建和合并后应按业务键查找。** [重建测试](src/tests.rs) 将事实先于实体写入新 Store，原先指向实体的编号现在指向事实。重建目录后，按业务键解析的载荷、规范覆盖和工程检查查询仍然一致。

对照 0.2.0 和 0.2.1 时，将输入从 Meros [1de90a6](https://github.com/MCB-SMART-BOY/meros/commit/1de90a6) 切换到 [v0.4.0](https://github.com/MCB-SMART-BOY/meros/tree/v0.4.0)，两版都报告 275 行差异。更新后实体从 292 个变为 230 个，关系从 287 条变为 105 条。再增加一份规范和一个检查，给测试入口添加规范引用，实体和关系分别增至 232 个和 107 条。撤回这些改动后，两项计数恢复。各阶段的 CSR、JSON 和查询结果在两版间逐字节一致，旧程序也能读回新版结果。无效任务清单、截断快照和角色名称错误的关系都会让新版停止更新，原文件保持不变。

### 合并与完整扫描的实测

为模拟局部观察，从 Meros [v0.4.2](https://github.com/MCB-SMART-BOY/meros/tree/v0.4.2) 的两份源码副本中分别移除 `specs/object-model.md` 和 `specs/relation-semantics.md`，独立建档。两份索引共享 232 个实体键，其中 2 个在两边编号不同。合并后有 234 个实体、14 条事实和 110 条关系。

在 [1de90a6](https://github.com/MCB-SMART-BOY/meros/commit/1de90a6) 重复这个实验，另外从左侧副本的 `crates/meros-core/Cargo.toml` 和右侧副本的 `crates/meros/Cargo.toml` 中分别删去工作区内的包依赖声明。两边各自推导出 21 和 12 条间接依赖。合并后得到 27 条，其中 3 条只在合并后出现。

两轮实验中，交换输入顺序、再次合入左侧快照得到的 CSR 均与原始完整源码的全新索引逐字节相同。合并结果导出的 JSON 也与完整扫描一致。将左侧输入改由 0.2.1 生成，两轮都得到相同的 CSR，0.2.1 也能读回并通过 `check`。将两个源码版本的完整索引合并时，`package:meros:version` 值冲突，输出未创建。

## 本地开发与复验

在本仓库根目录运行 `cargo xtask help` 查看任务。开发工具有独立的清单和锁文件，只使用 Rust 标准库。

| 命令 | 检查内容 |
| --- | --- |
| `cargo xtask smoke` | 用两个临时样本运行下文的 CLI 复验，无需另一个仓库 |
| `cargo xtask quick` | 检查主包和 xtask 的格式，运行 Clippy、测试和 `smoke` |
| `cargo xtask ci` | 在 `quick` 通过后运行 `cargo package --locked`，与 GitHub Actions 一致 |
| `cargo xtask release-check` | 要求 Git 工作树干净，运行 `quick`，再由 `cargo publish --dry-run --locked` 打包并编译验证，不会上传 |

要复验真实的版本升级，请准备 Git、tar 和包含这两个标签的本地 Meros 仓库，按实际位置调整 `--repo`。

```sh
cargo xtask replay --repo ../meros --before v0.4.2 --after v0.4.3
```

`replay` 用 `git archive` 将两个提交解到临时目录，各自建档并运行 `check`。它要求直接合并时出现同键事实值冲突（这两个版本的冲突项是 `package:meros:version`），同时验证两个输入不变且没有产生输出。随后把旧索引的副本更新到新版本，与独立重建的新索引合并，核对合并结果的 CSR 和 JSON 与全新建档逐字节一致。换用没有事实冲突的两个提交时，复验会失败。

该命令不切换分支，不读写已有的 `.meros`，也不会自动在 CI 中访问其他仓库。

对比两份构建时，可追加 `--bin <文件>` 直接执行指定程序，或追加 `--out <新目录>` 留下复验结果。两个选项可单独使用，相对路径从调用目录解析。

```sh
cargo build --locked
cargo xtask replay --repo ../meros --before v0.4.2 --after v0.4.3 \
  --bin target/debug/meros-repo-index --out target/replay-baseline
```

指定程序找不到或执行失败时，命令返回错误。省略 `--bin` 时仍由 `cargo run --locked` 运行当前项目。复验通过后，`--out` 在已有的父目录下新建结果目录，拒绝覆盖原目录。目录中包含两次独立建档的 `before.csr` 和 `after.csr`、增量更新的 `updated.csr`、合并结果 `merged.csr` 和 `merged.json`。用相同的提交复验候选程序时另选输出目录，两次命令都成功后按同名文件逐字节对比。

升级依赖前，[Meros 的候选版本检查](https://github.com/MCB-SMART-BOY/meros/blob/bbc271bbaad9d87133750f2835d3a5167dcec700/docs/engineering/verification.md#candidates)用同一份 `meros-repo-index 0.2.2` 源码做了两次构建。基线使用锁定的 `meros 0.4.3` 和 `libmeros 0.1.0`，候选使用本地的 `meros 0.4.4` 和 `libmeros 0.1.1`。两次构建各通过 19 项产品测试。

输入从 Meros `v0.4.2` 切换到 `v0.4.3` 时，实体从 234 个增至 237 个，关系从 110 条增至 113 条，事实保持 14 条。两次构建都按预期拒绝了包版本冲突，更新和合并后，上述五个文件在两次构建间逐字节相同。

## 许可证

[MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE)
