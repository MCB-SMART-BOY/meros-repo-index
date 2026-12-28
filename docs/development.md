# 从源码构建与复验

[用户入口](../README.md) · [历史对照](history.md) · [版本记录](../CHANGELOG.md)

## 在独立检出中构建

完整源码包含命令行工具和工程任务 `xtask`，两者共享 [Cargo 工作区](../Cargo.toml) 和 `Cargo.lock`。注册表的安装包仅含产品及配套资料。开发和 CI 使用 Rust 最新 `stable` 通道，配合 rustfmt 与 Clippy。

```sh
git clone --branch v0.3.0 https://github.com/MCB-SMART-BOY/meros-repo-index.git
cd meros-repo-index
rustup toolchain install stable --profile minimal --component rustfmt --component clippy
cargo +stable xtask ci
cargo +stable xtask build
```

在仓库内运行 `cargo +stable run --locked -- --help` 查看命令。要在临时目录运行[示例](../README.md)，在切换目录前执行 `export PATH="$PWD/target/debug:$PATH"`，然后跳过安装步骤。若设置了 `CARGO_TARGET_DIR`，请把 `$PWD/target` 换成该目录的绝对路径。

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

准备 Git、tar 和含以下两个版本的本地 [Meros](https://github.com/MCB-SMART-BOY/meros) 仓库。只运行上面的构建与 CI 时不需要这个仓库。下面从本仓库根目录开始，假设 `../meros` 是新的克隆位置。

```sh
git clone https://github.com/MCB-SMART-BOY/meros.git ../meros
cargo +stable xtask replay --repo ../meros \
  --before v0.4.6 --after a129299a30b91c6927b4e4f29ac9a12bde10522f
```

`replay` 从 Git 归档解出两个版本，不切换原仓库分支，也不会使用已有索引。它需要两个**存在同键事实冲突**的提交，这里的冲突包括包版本。

1. 为两份源码分别建档并检查。尝试合并，核对 `repo_index.fact_conflict`、输入侧、退出码和标准输出，确认两份输入未变且没有生成输出。
2. 将旧快照的副本更新到新版本，重复更新，确认第二次没有改写内容。
3. 将更新后的快照与自身合并，再按两个顺序与全新快照合并。比较 CSR 和 JSON 的字节、规范与检查查询、实体类型、名称和路径。

在这组 Meros 0.4.6 和 0.5.0 的源码上，实体从 258 个增至 261 个，关系从 134 条增至 136 条，事实都是 14 条，其中 4 条的值发生变化。

可在命令末尾加 `--bin <文件>` 直接复验已构建的 0.3.0 程序。加 `--out <新目录>` 可保留 `before.csr`、`after.csr`、`updated.csr`、`merged.csr`、`merged.json`，父目录须存在。各次复验使用不同的输出目录。

若回放曾通过相对路径引用 `../libmeros` 的开发提交，加 `--libmeros <本地 libmeros Git 仓库>`。此时会将该仓库的 `HEAD` 一同归档到临时目录，两个版本共享这份源码。请先确认检出版本匹配，并记录其提交。正式发行版本的回放无需此参数。
