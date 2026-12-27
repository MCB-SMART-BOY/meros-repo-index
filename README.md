# meros-repo-index

一个给 Rust 工作区使用的本地索引工具。它能回答「哪些测试源码提到这份规范」「哪些工程检查会选中这个测试目标」「改动包依赖后，哪些间接依赖发生了变化」。

**先运行一次 `update`，之后可直接查询保存的快照。** 索引使用 [Meros](https://github.com/MCB-SMART-BOY/meros) 的内存 Store 和 CSR v1 快照。运行查询无需启动服务。

## 从开发源码运行

本地开发版本 **0.3.0** 使用同级检出的三个 Git 仓库。将本仓库、[meros](https://github.com/MCB-SMART-BOY/meros) 的 `master`、[libmeros](https://github.com/MCB-SMART-BOY/libmeros) 的 `main` 放到同一父目录，确保检出中已包含下列开发版本。只下载本仓库无法构建本版。

```text
parent/
  libmeros/             0.2.0
  meros/                crates/meros 0.5.0 与 crates/mechanisms/meros-dag 0.2.0
  meros-repo-index/     从这里执行以下命令
```

```sh
cargo +stable metadata --format-version 1 --locked > /dev/null
cargo +stable xtask ci
cargo +stable run --locked -- update --repo ../meros --state target/sample.csr
cargo +stable run --locked -- --diagnostic-format=json query --state target/sample.csr summary
```

开发检查从同级源码编译。锁文件记录路径包的版本，复现实验还需同时记录三个仓库的提交。外部依赖已缓存时，可设 `CARGO_NET_OFFLINE=true` 离线运行。下文的 `meros-repo-index` 可用 `cargo +stable run --locked --` 替代。

## 用历史发行版试一次

以下示例只使用已发行的 0.2.4，未提供新版诊断选项。准备最新 stable 通道的 Rust、Cargo 和 Git。在单独的空目录中检出 [Meros 0.4.6 的发行提交](https://github.com/MCB-SMART-BOY/meros/commit/20e9817d89e85a62a034b450446519b811e494ad)，便于复核结果。

```sh
cargo +stable install meros-repo-index --version '=0.2.4' --locked
git init -q meros
git -C meros fetch --depth 1 https://github.com/MCB-SMART-BOY/meros.git 20e9817d89e85a62a034b450446519b811e494ad
git -C meros checkout --quiet --detach FETCH_HEAD
meros-repo-index update --repo meros --state index.csr
meros-repo-index check --repo meros --state index.csr
meros-repo-index query --state index.csr coverage
```

第一次建档后，`check` 输出如下。

```text
ok store=meros-repo-index-v1 revision=8 entities=258 facts=14 relations=134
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

切换分支或修改文件后，先运行 `check`。发现差异时，程序输出 `drift:` 行并以状态码 1 退出。确认要同步后，再运行相同的 `update`。只修改规范标题时，规范、标题和指向规范的关系都保留原编号。输入没有变化时，已有快照的修订号和文件都保持不变。空工作区首次运行也会生成快照。读取或解析失败也会返回 1，具体原因见标准错误。

每份工作区使用单独的状态文件，同一时间只让一个进程写入。导出 JSON 时另选文件名。程序拒绝让 JSON 输出覆盖输入快照，在 Unix 上也会检查硬链接。更新和导出都先在同目录独占创建临时文件，写入并同步成功后再替换目标。重要快照请另存备份，遇到截断文件时可恢复备份，或指定新文件重新建档。

## 判断差异、错误与输出状态

0.3.0 的默认文本用操作和输入位置定位错误，保留 `check` 的 `drift:` 标准输出和退出码 1。差异行只说明记录类别与变化，不打印事实值、路径和业务键。要在本机核对内容，可另行使用 `query` 或将两份索引分别导出为 JSON。

查询先检查命令、参数个数与非空要求，再读取快照。未知查询或缺少参数时返回 `repo_index.usage`。带有有效参数的 `relations` 需要先读档才能确定该关系是否存在。

供程序使用时，将 `--diagnostic-format=json` 放在子命令之前。成功时保留原有的标准输出格式。失败时返回 1，标准错误包含一行 JSON，参数值、文件名、载荷与原始错误链不进入诊断。成功的查询和导出仍然是本地数据，分享前应自行审阅。

```sh
meros-repo-index --diagnostic-format=json query --state cut.csr summary
meros-repo-index --diagnostic-format=json merge left.csr right.csr --out combined.csr
```

一字节的 `cut.csr` 和两份同键事实值不同的索引分别产生以下诊断。程序应读字段，字段顺序不作保证。

```json
{"code":"repo_index.state_truncated","operation":"query","query":"summary","stage":"recover","role":"state","outcome":"failed","action":"restore_or_rebuild"}
{"code":"repo_index.fact_conflict","operation":"merge","stage":"merge","role":"right","outcome":"failed","action":"compare_inputs"}
```

| 结果 | 处置 |
| --- | --- |
| `different` | `check` 确认有差异。JSON 模式下标准输出为空，标准错误一行 `repo_index.drift` 和差异条数 `count`，退出 1。先核对检出和快照。含扩展关系的索引仍可查询，`check` 会报告不兼容 |
| `failed` | 根据 `code`、`stage` 和 `action` 处理。缺档为 `repo_index.state_missing`，版本或身份不符分别为 `repo_index.state_version`、`repo_index.state_identity`。截断时保留原档，恢复备份或另名重建 |
| `unknown` | 在替换或链接目标时未能确认结果。先核对目标，避免重复写入 |
| `saved` | 文件已保存。单独清理临时文件失败时，`repo_index.cleanup` 为告警，退出 0。若打印回执失败，`repo_index.stdout` 返回 1，仍注明已保存。`update` 此时另给 `changed` 表示是否实际创建或替换了快照。空工作区首次建档也算创建，成功回执原有的 `changed` 统计仍只反映记录变动。主错误和清理失败并存时，`warning` 单列清理告警 |

`role` 指出现问题的输入或输出位置，可取 `state`、`left`、`right`、`repo` 或 `out`。合并读到右侧才发现冲突时，两份快照都需要复核。查询仅回传已识别的 `query` 种类。关系声明的目标类型与基数错误分别为 `repo_index.schema_target` 和 `repo_index.schema_multiplicity`，`schema_role` 指模型要求的角色。严格读取时，`repo_index.relation_scan` 表示无法开始扫描，`repo_index.invalid_relation` 表示某条关系不符合要求。内部保留第一条出错关系的编号和原错，诊断不公开编号。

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

合并计算的是观察集合。同一份或不同输入中的平行直接关系，只要角色、端点和来源标记相同，合并后就保留一条。需要区分每次记录时，请保留原始存档并分别查询。工具在各自快照中查找实体键，再在新 Store 中重建引用并重新推导间接依赖。若一边只推导出间接依赖，另一边直接观察到同一依赖，合并后只保留直接记录。单份输入含重复实体键或事实键时，请先核对 `check` 输出，在对应的检出上对副本执行 `update` 修复。冲突时不会创建输出，也不会修改输入。合并先写同目录的临时文件，完成后通过硬链接创建目标文件。请使用支持硬链接的文件系统，目标名必须尚未使用。

## 输入范围

- `update` 和 `check` 需要工作区根目录的 `Cargo.toml` 和 `xtask/tasks.toml`。省略 `--repo` 时使用当前目录。任务清单采用 [Meros 的格式](https://github.com/MCB-SMART-BOY/meros/blob/20e9817d89e85a62a034b450446519b811e494ad/xtask/tasks.toml)，每个 `[tasks.NAME]` 需提供非空字符串数组 `argv`，第一项必须是非空白的程序名。
- [扫描器](src/scan.rs) 调用 `cargo metadata --no-deps`，只连接工作区成员之间的依赖，包含开发依赖。按工作区中的包名和目标类型、名称匹配。相同类型和名称的目标指向不同路径时会报告冲突。
- Git 工作树取已跟踪文件和未被忽略的新文件，排除已删除或变为目录的旧文件，即使这些变化尚未暂存。带 `.git` 的仓库在 `git ls-files` 出错时停止，避免把忽略文件写入索引。独立源码归档通过目录遍历扫描。
- 规范来自 `specs/` 直属的 Markdown 文件。按 Cargo 测试目标入口源码中的规范文件名或名称查找引用，注释也可能命中。检查命令识别显式的 `--test`、`--example` 和 `--lib`，不会执行这些命令。可重复使用 `-p` 或 `--package` 指定多个包。只匹配这些包的目标，并在 `--` 处停止解析。工具按名称匹配，不会展开 Cargo 包选择通配符。

## 升级已有索引

0.3.0 沿用 CSR v1、原 Store 身份和 JSON 导出格式。以下为 0.2.4 的历史兼容实测。

0.2.4 可以直接读取 0.1.0 到 0.2.3 的 CSR v1 存档。Store 身份仍为 `meros-repo-index-v1`，JSON 格式仍为 `meros-repo-index-export-v1`。0.2.4 的发行锁使用 crates.io 正式包 `meros 0.4.6`、`libmeros 0.1.3` 和 `meros-dag 0.1.2`。

**先保留原档，再用副本核对差异。** 下面以同一份 Meros 检出为例。先查看 `check` 输出，确认差异符合预期后再执行更新和复查。

```sh
cp index.csr upgrade.csr
meros-repo-index query --state upgrade.csr summary
meros-repo-index check --repo meros --state upgrade.csr
```

```sh
meros-repo-index update --repo meros --state upgrade.csr
meros-repo-index check --repo meros --state upgrade.csr
meros-repo-index query --state upgrade.csr checks
```

- 多包检查可能产生新的 `index.checked_by` 关系。以开头的 Meros 0.4.6 检出为例，从 0.2.3 升级后，`build-no-std` 和 `lint-no-std` 各补上 `meros_core`、`meros_dag` 两个库，关系数从 130 增至 134。旧程序仍能读取新版快照，按旧规则运行 `check` 时会报告这四条额外关系。
- 若间接依赖的推导依据引用了已删除的关系编号，`check` 会报告异常，`update` 会从当前直接关系重新推导。含扩展关系、Scope 或来源并非 `observed` 的实体、事实的快照仍可查询。`check` 会报告不兼容，`update` 和 `merge` 会拒绝写入。
- 遇到重复的实体或事实，`check` 报告重复次数。`update` 保留该键最早的编号，修复指向重复实体的关系。导出时能看到同一对端点上的每条关系，绑定顺序与存档一致。
- 恢复存档时先检查四种关系的声明，即使没有记录也会检查。每种关系有两个指定角色，各自必须绑定一个实体。例如 `index.validates` 需要 `test` 和 `spec`。只有 `index.depends_on` 声明从 `dependent` 到 `dependency` 的传递规则，缺少或颠倒该规则会导致拒绝读取。`update` 遇到这类错误时保留原文件，可从备份恢复，或另选文件名重建。

### 如何核对增量更新

[索引模型](src/model.rs) 通过一个 `Model<BoundStore>` 声明两种载荷、快照编解码器、四种关系和依赖传递规则。新建用 `bound`，保存用 `export`，恢复用 `recover`。检查、更新和合并都通过 `collect_existing` 按每份快照自己的编号解析实体键和具名角色。更新时允许修复旧存档的重复键，选定保留的编号后再写入关系，同一事务跳过未变化的实体和事实。

**原样恢复保留局部编号，重建和合并后应按业务键查找。** [重建测试](src/tests.rs) 将事实先于实体写入新 Store，原先指向实体的编号现在指向事实。重建目录后，按业务键解析的载荷、规范覆盖和工程检查查询仍然一致。

用 0.1.0、0.2.0、0.2.1、0.2.2 和 0.2.3 分别为 Meros [v0.4.2](https://github.com/MCB-SMART-BOY/meros/tree/v0.4.2) 建档。用 0.2.4 将每份副本更新到 [v0.4.3](https://github.com/MCB-SMART-BOY/meros/tree/v0.4.3)，与全新索引按业务键核对实体、事实、角色、来源、路径和查询，结果一致。五个旧程序都能读回更新后的 CSR 并导出相同的 JSON。双向 `check` 的四条差异均来自多包检查。

### 合并与完整扫描的实测

为模拟局部观察，从 Meros [v0.4.2](https://github.com/MCB-SMART-BOY/meros/tree/v0.4.2) 的两份源码副本中分别移除 `specs/object-model.md` 和 `specs/relation-semantics.md`，独立建档。两份索引各有 233 个实体和 13 条事实。合并后有 234 个实体、14 条事实和 114 条关系。

在 [1de90a6](https://github.com/MCB-SMART-BOY/meros/commit/1de90a6) 重复这个实验，另外从左侧副本的 `crates/meros-core/Cargo.toml` 和右侧副本的 `crates/meros/Cargo.toml` 中分别删去工作区内的包依赖声明。两边各自推导出 21 和 12 条间接依赖。合并后得到 27 条，其中 3 条只在合并后出现，分别从 `meros` 指向 `meros-codec-csr`、`meros-derivation-transitive` 和 `meros-query-indexed`。

两轮实验中，交换输入顺序、再次合入左侧快照得到的 CSR 均与原始完整源码的全新索引逐字节相同。合并结果导出的 JSON 也与完整扫描一致。若直接合并 Meros `v0.4.2` 和 `v0.4.3` 的完整索引，`package:meros:version` 的值冲突，程序会保留输入且不创建输出。

## 本地开发与复验

仓库通过 [rust-toolchain.toml](rust-toolchain.toml) 选择 Rust 的 `stable` 通道，使用 rustfmt 和 Clippy。使用 rustup 时可先运行 `rustup update stable` 更新到最新稳定版。[CI](.github/workflows/ci.yml) 安装 stable 及这两个组件，执行 `cargo +stable xtask ci`。

[根工作区](Cargo.toml) 包含命令行工具和复验工具 [xtask](xtask/Cargo.toml)，共享 Rust 2024 edition、`serde_json` 和根目录的 `Cargo.lock`。默认成员是 `meros-repo-index`，`cargo build --locked` 构建产品，`cargo test --workspace --locked` 测试两个成员。xtask 只随完整仓库源码提供，已从 crates.io 发行包中排除。在仓库根目录运行 `cargo xtask help` 查看工程任务。

| 命令 | 检查内容 |
| --- | --- |
| `cargo xtask build`、`cargo xtask check`、`cargo xtask test` | 分别构建产品、检查工作区全部目标和运行工作区测试，都使用 `--locked` |
| `cargo xtask smoke` | 用两个临时样本运行下文的 CLI 复验，无需指定历史提交 |
| `cargo xtask quick` | 检查整个工作区的格式，对所有目标运行 Clippy，再运行工作区测试和 `smoke` |
| `cargo xtask ci` | 完整解析锁定依赖图，再运行 `quick`。GitHub Actions 并排检出三个源码仓后执行 |
| `cargo xtask package` | 运行 `cargo package --package meros-repo-index --locked`，按注册表依赖验证发行包 |
| `cargo xtask release-check` | 要求 Git 工作树干净，运行 `quick`，再由 `cargo publish --package meros-repo-index --dry-run --locked` 打包并编译验证，不会上传 |

当前开发依赖尚未全部发行。正式打包和发布预演要求注册表中已存在相应的新版本。先核验并提供 libmeros 和 meros-dag，再提供 meros，最后验证本工具。开发检查通过只说明本地源码组合可用。

要复验真实的版本升级，请准备 Git、tar 和同时包含 `v0.4.5` 标签和 0.4.6 发行提交的本地 Meros 仓库。还需保留同级 `libmeros` Git 检出。历史示例中的浅检出只有一个提交，复验时请使用完整克隆并按实际位置调整 `--repo`。

```sh
cargo xtask replay --repo ../meros --before v0.4.5 --after 20e9817d89e85a62a034b450446519b811e494ad
```

`replay` 用 `git archive` 将两个 Meros 提交和同级 libmeros 的 `HEAD` 解到临时目录，供新版工程解析相对路径。随后分别建档并运行 `check`。它要求直接合并时出现同键事实值冲突（这两个版本的冲突项是 `package:meros:version`），同时验证两个输入不变且没有产生输出。换用没有事实冲突的两个提交时，复验会失败。

随后将旧索引副本更新到新版本，并重复更新一次确认 CSR 内容没有变化。程序先将增量索引和它自身合并，再与全新索引按两个顺序合并。三次产生的 CSR 和 JSON 都应与全新建档逐字节相同。单独合并增量索引可以发现仅靠另一份输入补齐的遗漏。复验还会核对 `coverage`、`checks` 及实体的类型、名称和路径。

该命令不切换分支，不读写已有的 `.meros`。日常 CI 只回放临时样本。

两份构建都需要支持新版 JSON 诊断，复验会解析并核对冲突原因、输入侧、退出码与空标准输出。对比时可追加 `--bin <文件>` 直接执行指定程序，或追加 `--out <新目录>` 留下复验结果。两个选项可单独使用，相对路径从调用目录解析。

```sh
cargo build --locked
cargo xtask replay --repo ../meros --before v0.4.5 --after 20e9817d89e85a62a034b450446519b811e494ad \
  --bin target/debug/meros-repo-index --out target/replay-baseline
```

指定程序找不到或执行失败时，命令返回错误。省略 `--bin` 时由 `cargo run --package meros-repo-index --locked` 运行产品。复验通过后，`--out` 在已有的父目录下新建结果目录，拒绝覆盖原目录。目录中包含两次独立建档的 `before.csr` 和 `after.csr`、增量更新的 `updated.csr`、合并结果 `merged.csr` 和 `merged.json`。用相同的提交复验候选程序时另选输出目录，两次命令都成功后按同名文件逐字节对比。

0.2.4 的实测输入从 Meros 0.4.5 切换到 0.4.6 时，实体从 245 个增至 258 个，关系从 127 条增至 134 条。事实保持 14 条，其中 4 条的值发生变化。旧版的依赖对照结果见[版本记录](CHANGELOG.md#023)。

## 许可证

[MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE)
