# meros-repo-index

一个给 Rust 工作区使用的本地索引工具。它能回答「哪些测试源码提到这份规范」「哪些工程检查会选中这个测试目标」「改动包依赖后，哪些间接依赖发生了变化」。

**先运行一次 `update`，之后可直接查询保存的快照。** 索引使用 [Meros](https://github.com/MCB-SMART-BOY/meros) 的内存 Store 和 CSR v1 快照。运行查询无需启动服务。

## 用 Meros 仓库试一次

准备稳定版 Rust、Cargo 和 Git。在一个空目录运行以下命令。示例固定 Meros 源码版本，便于复核结果。

```sh
cargo install meros-repo-index --version 0.2.0 --locked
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

切换分支或修改文件后，先运行 `check`。发现差异时，程序输出 `drift:` 行并以状态码 1 退出。确认要同步后，再运行相同的 `update`。它保留未变记录的编号。输入没有变化时修订号不变。读取或解析失败也会返回 1，具体原因见标准错误。

每份工作区使用单独的状态文件，同一时间只让一个进程写入。导出 JSON 时另选文件名。重要快照请另存备份，遇到截断文件时可恢复备份，或指定新文件重新建档。

## 输入范围

- `update` 和 `check` 需要工作区根目录的 `Cargo.toml` 和 `xtask/tasks.toml`。省略 `--repo` 时使用当前目录。任务清单采用 [Meros 的格式](https://github.com/MCB-SMART-BOY/meros/blob/v0.4.0/xtask/tasks.toml)，每个 `[tasks.NAME]` 需提供字符串数组 `argv`。
- [扫描器](src/scan.rs) 调用 `cargo metadata --no-deps`，只连接工作区成员之间的依赖，包含开发依赖。按工作区中的包名和目标类型、名称匹配。相同类型和名称的目标指向不同路径时会报告冲突。
- 规范来自 `specs/` 直属的 Markdown 文件。按 Cargo 测试目标入口源码中的规范文件名或名称查找引用，注释也可能命中。检查命令识别显式的 `--test`、`--example` 和 `--lib` 等选项，不会执行这些命令。

## 从 0.1.0 升级

0.2.0 使用 crates.io 的 `meros 0.4.1`，无需在相邻目录检出 `meros-core`。[四种关系](src/model.rs)各定义一份 `Links`，扫描时用 `bindings` 配对仓库里的业务键，写入事务时再分配对象编号，查询时沿相同角色正查和反查。Store 身份 `meros-repo-index-v1` 和 JSON 格式 `meros-repo-index-export-v1` 保持不变。

先复制原存档，用新版对副本运行 `query` 和 `check`。本次对照使用 0.1.0 源码与 `meros-core 0.3.0` 建档。将 Meros 输入从 [1de90a6](https://github.com/MCB-SMART-BOY/meros/commit/1de90a6) 切到 [v0.4.0](https://github.com/MCB-SMART-BOY/meros/tree/v0.4.0)，新旧程序都报告 275 行差异。增量更新后实体从 292 个变为 230 个，关系从 287 条变为 105 条。两版写出的 CSR、JSON 和查询输出逐字节一致，旧程序也能读回新版结果。无效任务清单和截断快照都被拒绝，原状态文件保持不变。

在本仓库运行 `cargo test --locked` 可检查查询方向、增量更新、推导重建、失败回滚和存档恢复。

## 许可证

[MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE)
