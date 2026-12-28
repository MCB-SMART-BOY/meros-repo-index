# 从源码构建、复验与贡献

[用户入口](../README.md) · [历史对照](history.md) · [版本记录](../CHANGELOG.md)

## 在独立检出中构建

如果你只是要扫描项目，请直接[安装命令行工具](../README.md#安装)。本页的工程命令需要完整源码。注册表的 `.crate` 含产品、测试和说明，缺少 `xtask` 工作区成员与 Cargo 别名。请使用 [GitHub 发行页](https://github.com/MCB-SMART-BOY/meros-repo-index/releases/tag/v0.3.0)中的 `-source.tar.gz` 或按下面的步骤克隆。

构建环境需要最新稳定版 Rust、Cargo、rustfmt 和 Clippy。首次克隆需要 Git。在新的 POSIX shell 中执行，第一条命令会新建临时目录。若已解开完整源码，进入解压后的根目录，从 `cargo +stable xtask ci` 开始。

```sh
work=$(mktemp -d) && cd "$work" || exit 1
git clone --branch v0.3.0 https://github.com/MCB-SMART-BOY/meros-repo-index.git
cd meros-repo-index
cargo +stable xtask ci
cargo +stable xtask build
cargo +stable run --locked -- --version
```

最终应看到 `meros-repo-index 0.3.0`。产品和工程任务共享 [Cargo 工作区](../Cargo.toml) 和锁文件。工程任务由 `cargo xtask` 调用，与被扫描项目的 [`xtask/tasks.toml`](usage.md#没有任务清单时) 分工不同。本工具的仓库本身就没有那份任务清单，不能直接当成扫描样本。

要用刚编译的程序做[首页示例](../README.md#在空目录复现)，默认构建目录下可先执行 `export PATH="$PWD/target/debug:$PATH"`。如果设置了 `CARGO_TARGET_DIR`，请用其绝对路径替换 `$PWD/target`。示例会切换目录，继续开发前请回到源码根目录。

## 选择工程检查

| 工程任务 | 内容 |
| --- | --- |
| `cargo xtask help` | 查看任务和参数 |
| `cargo xtask build`、`check`、`test` | 构建产品、检查全部工作区目标或执行工作区测试，均使用 `--locked` |
| `cargo xtask smoke` | 用两份临时样本运行 CLI 全流程 |
| `cargo xtask quick` | 检查格式，执行 Clippy、工作区测试和 `smoke` |
| `cargo xtask ci` | 用 `cargo metadata --format-version 1 --locked` 解析完整依赖图，再执行 `quick` |
| `cargo xtask package` | 按注册表依赖打包并编译验证产品 |
| `cargo xtask release-check` | 要求干净的 Git 工作树，运行 `quick` 和 `cargo publish --dry-run --locked`，不会上传 |

源码压缩包解开后可直接执行 `cargo +stable xtask ci`。缓存齐备时可设置 `CARGO_NET_OFFLINE=true`。发布预演需要完整 Git 检出。

## 用两个真实提交复验

这一步额外需要 Git、tar 和 [Meros](https://github.com/MCB-SMART-BOY/meros) 的两个提交。日常构建和 CI 无需该仓库。请在上面克隆的 `meros-repo-index` 根目录中继续。用新的临时目录存放样本，避免覆盖已有检出。

```sh
sample=$(mktemp -d) || exit 1
git clone https://github.com/MCB-SMART-BOY/meros.git "$sample/meros"
cargo +stable xtask replay --repo "$sample/meros" \
  --before v0.4.6 --after a129299a30b91c6927b4e4f29ac9a12bde10522f \
  --out "$sample/replay"
cargo +stable run --locked -- query --state "$sample/replay/after.csr" coverage
```

`replay` 从 Git 归档解出两个版本，不切换原仓库分支，也不会使用已有索引。它需要两个**存在同键事实冲突**的提交，这里的冲突包括包版本。

1. 为两份源码分别建档并检查。尝试合并，核对 `repo_index.fact_conflict`、输入侧、退出码和标准输出，确认两份输入未变且没有生成输出。
2. 将旧快照的副本更新到新版本，重复更新，确认第二次没有改写内容。
3. 将更新后的快照与自身合并，再按两个顺序与全新快照合并。比较 CSR 和 JSON 的字节、规范与检查查询、实体类型、名称和路径。

在这组 Meros 0.4.6 和 0.5.0 的源码上，实体从 258 个增至 261 个，关系从 134 条增至 136 条，事实都是 14 条，其中 4 条的值发生变化。

最后一条查询在上一步导出的新版本快照中查规范。找到 `spec object-model — 对象模型`，其中一组结果如下。

```text
  test release_metadata
    checks: release-metadata
```

这与[小型示例](../README.md#在空目录复现)中的 `trace` 和 `verify` 具有相同含义。也有测试显示 `checks: (none)`，表示没有找到显式选中它的任务。

`replay` 可加 `--bin <文件>` 直接复验已构建的 0.3.0 程序。示例中的 `--out <新目录>` 会保留 `before.csr`、`after.csr`、`updated.csr`、`merged.csr`、`merged.json`，父目录须存在。各次复验使用不同的输出目录。

若回放曾通过相对路径引用 `../libmeros` 的开发提交，加 `--libmeros <本地 libmeros Git 仓库>`。此时会将该仓库的 `HEAD` 一同归档到临时目录，两个版本共享这份源码。请先确认检出版本匹配，并记录其提交。正式发行版本的回放无需此参数。

## 提交改动前

要参与当前开发，请从主分支创建自己的工作分支。前面的标签检出用于复现正式版本。先确认当前分支和工作树，再开始编辑。

- 修改扫描规则时，在 [真实工作树测试](../tests/convergence.rs) 中补上相应的文件变化和查询结果。涉及编号、冲突或写入失败时，参考[模型测试](../src/tests.rs)，同时检查操作后的文件。
- 修改读者示例时，从空目录逐段运行。核对标准输出、标准错误、退出码和快照是否发生变化。检查[文档里的链接](../README.md#接下来要做什么)能否在解包后的目录中打开。
- 运行 `cargo +stable xtask ci`。提交说明里写明输入、预期结果、实际结果和复验命令。请使用合成样本，避免提交本地索引、业务路径或未审阅的导出。
