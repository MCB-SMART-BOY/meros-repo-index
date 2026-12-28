# 把上限改成 10 项，为什么测试还会通过？

先完成[首页的批量上限示例](../README.md#在空目录复现)，留在同一个临时目录。本页会修改这个例子的规范、实现和测试。请勿在自己的项目里照抄文件写入命令。

## 先只改规范

```sh
printf '# 每批最多 10 项\n' > specs/batch.md
meros-repo-index query --state index.csr coverage
cargo +stable test --test trace
```

查询仍显示“每批最多 8 项”。检查命令运行的测试也通过了，输出包含 `test limit ... ok`。打开 `tests/trace.rs` 就能看出原因。注释指向正确的规范，但断言仍检查数字 8，恰好与旧实现一致。

## 看快照和工作树的差异

```sh
meros-repo-index --diagnostic-format=json check --state index.csr
```

这次预期退出 1。标准输出为空，标准错误有一行 JSON，字段顺序可能不同。

```json
{"action":"review_changes","code":"repo_index.drift","count":1,"operation":"check","outcome":"different","role":"state","stage":"compare"}
```

`check` 重扫当前目录，与快照比较，发现一条差异。这里改过的是规范标题。`check` 没有刷新快照。其他错误也可能退出 1，脚本应读取[诊断字段](diagnostics.md#先看操作结果)。

## 用测试确认要求，再刷新索引

假设你确认新要求就是每批最多 10 项。先改断言，运行原来的检查。

```sh
cat > tests/trace.rs <<'EOF'
// 依据 specs/batch.md
#[test]
fn limit() { assert_eq!(limits::MAX, 10); }
EOF
cargo +stable test --test trace
```

这次预期测试失败，断言显示实际值 8、期望值 10。若 shell 开启了遇错即停，请分段执行。接着修改实现。

```sh
printf 'pub const MAX: u8 = 10;\n' > src/lib.rs
cargo +stable test --test trace
```

确认 `limit` 测试通过后，再同步快照。

```sh
meros-repo-index update --state index.csr
meros-repo-index check --state index.csr
meros-repo-index query --state index.csr coverage
```

`check` 现在退出 0，输出以 `ok store=` 开头。查询能读到新标题。

```text
spec batch — 每批最多 10 项
  test trace
    checks: verify
```

只改代码中的数字，保持文件、规范标题、引用和检查参数不变，索引可能完全没有差异。`check` 能验证的是[被记录的内容](model.md)，用例是否合理仍需要人审阅。

接着可以[导出这份快照](export.md)，或[在副本上练习升级与合并](snapshots.md)。
