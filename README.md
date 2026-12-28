# meros-repo-index

`meros-repo-index` 是给 Rust 工作区建本地索引的命令行工具。改了规范，可以用它查哪些测试提到了这份规范、哪些检查选中了这些测试。**扫描要求工作区根目录同时有 `Cargo.toml` 和 `xtask/tasks.toml`。**

- 普通 Cargo 项目缺少任务清单时，首次建档会失败，JSON 诊断码是 `repo_index.task_registry`。可先[创建最小清单](docs/usage.md#没有任务清单时)，内容为 `[tasks]`。无需编写 xtask 程序，已有程序也不能代替清单。
- 只想查外部依赖、反向依赖或比较升级前后的 Cargo 解析结果，请看 [cargo-impact-map](https://github.com/MCB-SMART-BOY/meros/blob/v0.5.0/tools/cargo-impact-map/README.md)，它不需要任务清单。

## 改了批量上限，该跑哪个测试？

搜索 `batch.md` 能找到提到它的文件。把测试入口和任务参数一起索引后，一次 `coverage` 查询还能查到对应的检查名。下面的例子会得到这三行。

```text
spec batch — 每批最多 8 项
  test trace
    checks: verify
```

`trace` 是测试目标，`verify` 是清单中的检查名。**这条线索来自源码和命令声明，测试结果要另行验证。**

## 安装

准备 rustup、最新 stable Rust 和 Cargo。在 Git 工作树中扫描还需要 Git。确认 Cargo 的安装目录在 `PATH` 中。

```sh
cargo +stable install meros-repo-index --version '=0.3.0' --locked
meros-repo-index --version
```

最后应看到 `meros-repo-index 0.3.0`。[正式发行附件](https://github.com/MCB-SMART-BOY/meros-repo-index/releases/tag/v0.3.0)提供源码和校验文件。

## 在空目录复现

在同一个 POSIX shell 中执行。下列命令新建临时目录和一个没有外部依赖的示例包。

```sh
if demo=$(mktemp -d) && cd "$demo"; then
    cargo +stable init --quiet --lib --vcs none --name limits .
    mkdir specs tests xtask
    printf '# 每批最多 8 项\n' > specs/batch.md
    printf 'pub const MAX: u8 = 8;\n' > src/lib.rs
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
    meros-repo-index check --state index.csr
    meros-repo-index query --state index.csr coverage
else
    printf '%s\n' '无法进入临时目录。请先检查临时目录权限，暂勿继续下一步。' >&2
fi
```

`check` 应输出以 `ok store=` 开头的一行，最后一条显示开头的三行。`update` 保存 `index.csr`，`query` 只看这份快照。留在示例目录，[把上限改成 10 项](docs/tutorial.md)，看看为什么规范变了，测试依然可能通过。

## 接下来要做什么

- **用自己的项目**　[准备任务清单和建档](docs/usage.md) · [查询语法与匹配规则](docs/reference.md) · [导出 JSON](docs/export.md)
- **维护快照**　[检查、升级与合并](docs/snapshots.md) · [错误码与恢复](docs/diagnostics.md)
- **理解和改进工具**　[从源码引用到关系](docs/model.md) · [构建、复验和贡献](docs/development.md) · [版本记录](CHANGELOG.md)

[MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE)
