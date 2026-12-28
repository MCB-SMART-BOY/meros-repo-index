# 0.2.4 及更早版本的复验记录

[升级已有快照](snapshots.md#用副本升级) · [本版复验命令](development.md#用两个真实提交复验) · [版本记录](../CHANGELOG.md)

以下数据保留自 0.2.4 文档，对应当时的程序和样本。

## 如何核对增量更新

[0.2.4 的索引模型](https://github.com/MCB-SMART-BOY/meros-repo-index/blob/v0.2.4/src/model.rs) 通过一个 `Model<BoundStore>` 声明两种载荷、快照编解码器、四种关系和依赖传递规则。新建用 `bound`，保存用 `export`，恢复用 `recover`。检查、更新和合并都通过 `collect_existing` 按每份快照自己的编号解析实体键和具名角色。更新时允许修复旧存档的重复键，选定保留的编号后再写入关系，同一事务跳过未变化的实体和事实。

**原样恢复保留局部编号，重建和合并后应按业务键查找。** [0.2.4 的重建测试](https://github.com/MCB-SMART-BOY/meros-repo-index/blob/v0.2.4/src/tests.rs) 将事实先于实体写入新 Store，原先指向实体的编号现在指向事实。重建目录后，按业务键解析的载荷、规范覆盖和工程检查查询仍然一致。

用 0.1.0、0.2.0、0.2.1、0.2.2 和 0.2.3 分别为 Meros [v0.4.2](https://github.com/MCB-SMART-BOY/meros/tree/v0.4.2) 建档。用 0.2.4 将每份副本更新到 [v0.4.3](https://github.com/MCB-SMART-BOY/meros/tree/v0.4.3)，与全新索引按业务键核对实体、事实、角色、来源、路径和查询，结果一致。五个旧程序都能读回更新后的 CSR 并导出相同的 JSON。双向 `check` 的四条差异均来自多包检查。

## 合并与完整扫描的实测

为模拟局部观察，从 Meros [v0.4.2](https://github.com/MCB-SMART-BOY/meros/tree/v0.4.2) 的两份源码副本中分别移除 `specs/object-model.md` 和 `specs/relation-semantics.md`，独立建档。两份索引各有 233 个实体和 13 条事实。合并后有 234 个实体、14 条事实和 114 条关系。

在 [1de90a6](https://github.com/MCB-SMART-BOY/meros/commit/1de90a6) 重复这个实验，另外从左侧副本的 `crates/meros-core/Cargo.toml` 和右侧副本的 `crates/meros/Cargo.toml` 中分别删去工作区内的包依赖声明。两边各自推导出 21 和 12 条间接依赖。合并后得到 27 条，其中 3 条只在合并后出现，分别从 `meros` 指向 `meros-codec-csr`、`meros-derivation-transitive` 和 `meros-query-indexed`。

两轮实验中，交换输入顺序、再次合入左侧快照得到的 CSR 均与原始完整源码的全新索引逐字节相同。合并结果导出的 JSON 也与完整扫描一致。若直接合并 Meros `v0.4.2` 和 `v0.4.3` 的完整索引，`package:meros:version` 的值冲突，程序会保留输入且不创建输出。
