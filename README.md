# meros-repo-index

改了一份规范，该看哪些测试？`meros-repo-index` 把 Rust 工作区里的包依赖、规范、测试入口和检查命令存进一个本地快照。你可以离线查询快照，也可以把它与当前检出比较。

扫描需要 Cargo 项目和根目录的 `xtask/tasks.toml`。工具读取源码和命令声明，**测试是否通过要看实际运行结果**。

## 从一份规范找到测试

准备 Rust stable 和 Cargo。在 Git 工作树里扫描时还需要 Git。

```sh
cargo +stable install meros-repo-index --version '=0.3.0' --locked
meros-repo-index --version
meros-repo-index --help
```

在同一个 POSIX shell 中依次运行下列代码。示例会新建临时目录，所有操作都在其中进行。

```sh
demo=$(mktemp -d) && cd "$demo" || exit 1
mkdir -p src tests specs xtask
cat > Cargo.toml <<'EOF'
[workspace]
[package]
name = "limits"
version = "0.1.0"
edition = "2024"
EOF
printf 'pub const MAX: u8 = 8;\n' > src/lib.rs
printf '# 每批最多 8 项\n' > specs/batch.md
cat > tests/trace.rs <<'EOF'
// 依据 specs/batch.md
#[test]
fn limit() { assert_eq!(limits::MAX, 8); }
EOF
cat > xtask/tasks.toml <<'EOF'
[tasks.verify]
argv = ["cargo", "test", "--test", "trace"]
EOF
meros-repo-index update --state index.csr
meros-repo-index query --state index.csr coverage
```

最后一条命令会列出引用 `batch.md` 的测试和选中它的检查。

```text
spec batch — 每批最多 8 项
  test trace
    checks: verify
```

现在改一下标题，再查询一次。

```sh
printf '# 每批至多 8 项\n' > specs/batch.md
meros-repo-index query --state index.csr coverage
meros-repo-index --diagnostic-format=json check --state index.csr
```

`query` 仍显示旧标题。`check` 读取当前工作树，发现标题变化，退出码为 1，标准错误只有一行。

```json
{"action":"review_changes","code":"repo_index.drift","count":1,"operation":"check","outcome":"different","role":"state","stage":"compare"}
```

确认改动符合预期后再刷新。此时 `check` 返回 0，查询显示“每批至多 8 项”。最后一条命令才实际运行测试。

```sh
meros-repo-index update --state index.csr
meros-repo-index check --state index.csr
meros-repo-index query --state index.csr coverage
cargo +stable test --test trace
```

## 在自己的仓库中使用

- [扫描、查询和导出](docs/usage.md) 介绍任务清单、匹配规则、空结果和四种关系。
- [合并与升级](docs/snapshots.md) 说明何时取并集，何时从当前工作树重建，以及如何保留原件。
- [错误码和恢复步骤](docs/diagnostics.md) 帮助脚本区分正常差异、输入冲突、损坏和写入结果不明。
- [源码构建与复验](docs/development.md) 提供 `cargo xtask` 命令和真实版本对照。另见[版本记录](CHANGELOG.md)和[发行附件](https://github.com/MCB-SMART-BOY/meros-repo-index/releases/tag/v0.3.0)。

索引使用 [Meros](https://github.com/MCB-SMART-BOY/meros) 的 CSR v1 快照。成功输出和导出的 JSON 可包含项目路径、名称和事实值，交给其他人或 Agent 前请先检查内容。

[MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE)
