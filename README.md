# meros-repo-index

一个给 Rust 工作区使用的本地索引工具。它能回答「哪些测试源码提到这份规范」「哪些工程检查会选中这个测试目标」「改动包依赖后，哪些间接依赖发生了变化」。

**先运行一次 `update`，之后可直接查询保存的快照。** 索引使用 [Meros](https://github.com/MCB-SMART-BOY/meros) 的内存 Store 和 CSR v1 快照。运行查询无需启动服务。

## 用 Meros 仓库试一次

准备稳定版 Rust、Cargo 和 Git。在一个空目录运行以下命令。示例固定 Meros 源码版本，便于复核结果。

```sh
cargo install meros-repo-index --version 0.2.1 --locked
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

## 输入范围

- `update` 和 `check` 需要工作区根目录的 `Cargo.toml` 和 `xtask/tasks.toml`。省略 `--repo` 时使用当前目录。任务清单采用 [Meros 的格式](https://github.com/MCB-SMART-BOY/meros/blob/v0.4.0/xtask/tasks.toml)，每个 `[tasks.NAME]` 需提供字符串数组 `argv`。
- [扫描器](src/scan.rs) 调用 `cargo metadata --no-deps`，只连接工作区成员之间的依赖，包含开发依赖。按工作区中的包名和目标类型、名称匹配。相同类型和名称的目标指向不同路径时会报告冲突。
- 规范来自 `specs/` 直属的 Markdown 文件。按 Cargo 测试目标入口源码中的规范文件名或名称查找引用，注释也可能命中。检查命令识别显式的 `--test`、`--example` 和 `--lib` 等选项，不会执行这些命令。

## 升级已有索引

0.2.1 使用 crates.io 的 `meros 0.4.2`，可以直接读取 0.1.0 和 0.2.0 的 CSR v1 存档。Store 身份仍为 `meros-repo-index-v1`，JSON 格式仍为 `meros-repo-index-export-v1`。升级时先复制原存档，对副本运行 `query` 和 `check`。

- 遇到重复的实体或事实，`check` 报告重复次数。`update` 保留该键最早的编号，修复指向重复实体的关系。导出时能看到同一对端点上的每条关系，绑定顺序与存档一致。
- 恢复存档时先检查四种关系的声明，即使没有记录也会检查。每种关系有两个指定角色，各自必须绑定一个实体。例如 `index.validates` 需要 `test` 和 `spec`。只有 `index.depends_on` 声明从 `dependent` 到 `dependency` 的传递规则，缺少或颠倒该规则会导致拒绝读取。`update` 遇到这类错误时保留原文件，可从备份恢复，或另选文件名重建。

### 如何核对增量更新

[索引模型](src/model.rs) 用 `Objects` 声明实体和事实，复用同一类型键注册 Store 与快照编解码器。扫描时按「类型、名称」标识实体，按「主体、属性」标识事实。事务里跳过未变的实体和事实。确认重复记录的去留后，`ObjectMap` 将实体键关联到本次写入使用的编号，再由 `Links` 写入关系。

对照 0.2.0 和 0.2.1 时，将输入从 Meros [1de90a6](https://github.com/MCB-SMART-BOY/meros/commit/1de90a6) 切换到 [v0.4.0](https://github.com/MCB-SMART-BOY/meros/tree/v0.4.0)，两版都报告 275 行差异。更新后实体从 292 个变为 230 个，关系从 287 条变为 105 条。再增加一份规范和一个检查，给测试入口添加规范引用，实体和关系分别增至 232 个和 107 条。撤回这些改动后，两项计数恢复。各阶段的 CSR、JSON 和查询结果在两版间逐字节一致，旧程序也能读回新版结果。无效任务清单、截断快照和角色名称错误的关系都会让新版停止更新，原文件保持不变。

在本仓库运行 `cargo test --locked` 可检查编号保留、重复键修复、角色校验、推导重建、失败回滚和存档恢复。

## 许可证

[MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE)
