# 从源码引用到关系

[示例工作区](../README.md#在空目录复现) · [扫描规则](reference.md#匹配规则) · [合并快照](snapshots.md#合并同一工作区的两份观察)

## 一次查询用了哪两条线索

`tests/trace.rs` 提到了 `specs/batch.md`。搜索文件名就能找到这个入口，但任务表只写了 `--test trace`，里面没有规范名。反过来，单看任务表也不知道这个测试在检查什么。

[扫描器](../src/scan.rs) 用 Cargo 的目标名称把两条线索接起来。可以在首页示例目录看到这两条关系。

```sh
meros-repo-index query --state index.csr relations index.validates
meros-repo-index query --state index.csr relations index.checked_by
```

```text
index.validates test=target.test:trace spec=spec:batch provenance=observed
index.checked_by check=check:verify target=target.test:trace provenance=observed
```

`coverage` 从规范出发，先反查 `test`，再用同一目标反查 `check`。`checks` 从检查出发看目标。`observed` 表示扫描时找到了文本或参数依据。注释可能过时，测试也可能间接调用其他文件中的代码。[上限改为 10 的实验](tutorial.md)展示了这些线索为什么仍需要人工判断。

## 为什么工作树变了，查询却没变

[模型](../src/model.rs) 将包、目标、文件、规范和检查记为**实体**，将包版本和规范标题记为**事实**，再用带角色的**关系**记录它们之间的联系。`update` 把这组记录保存在 [Meros](https://github.com/MCB-SMART-BOY/meros/tree/v0.5.0) 的 CSR v1 快照里。之后即使离开原仓库，也可以直接查询这份文件。

代价是查询没有实时性。切换分支后，应先用 `check` 比较当前检出和快照。即使比较通过，也只能说明所记录的内容相符。规范正文、断言内容、测试运行记录和完整源码都不能从快照中还原。

## 为什么合并时不能照抄编号

两个独立扫描都可能有一条编号为 6 的记录。它在左档指向测试，右档里可能指向别的对象。即使两个文件写着相同的 `store_id`，这个编号也只在各自的文件里有效。

[合并实现](../src/model.rs) 先在各自的快照里解析编号，再按业务键辨认同一项。实体看类型与名称，事实看主体与属性，关系看关系名和每个角色绑定的实体。例如 `verify` 的 `check` 角色和 `trace` 的 `target` 角色各有含义，即使两个档案的绑定顺序相反也能匹配。

假如左档记录了包 A 依赖 B，右档记录了 B 依赖 C，合并后才能推导 A 间接依赖 C。旧档中的推导编号无法直接沿用，所以工具基于合并后的直接观察重新推导。若另有 A 直接依赖 C 的观察，结果保留直接记录。[历史对照](history.md#合并与完整扫描的实测)给出两份局部扫描合并后新增依赖的实测例子。

取并集时，一边没有某项记录，可能是那次扫描没有观察到，也可能是后来删掉了。工具无法在这里替你判断删除意图。要以当前工作树为准，请用 `update`。
