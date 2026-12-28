# 保存、升级和合并快照

[第一次建档](usage.md#首次建档) · [命令参考](reference.md) · [失败恢复](diagnostics.md)

| 目标 | 操作 |
| --- | --- |
| 判断当前工作树是否与快照一致 | `check` |
| 用当前工作树同步索引，包括删除已消失的记录 | `update` |
| 把同一工作区的两份观察取并集 | `merge` |
| 保留一份可供其他工具检查的数据 | [`export-json`](export.md)，另存原始 CSR |

为每个工作区单独保存快照。写入前请确保没有其他进程在改同一个文件。文件的 Store 身份恒为 `meros-repo-index-v1`，无法据此判断仓库来源。保留重要快照时同时记录检出提交和未提交的改动。

## 用副本升级

0.3.0 沿用 CSR v1 和导出格式 `meros-repo-index-export-v1`。下面可以接着[首页示例](../README.md#在空目录复现)练习。升级自己的旧档时，先回到与它对应的工作区根目录，把 `index.csr` 换成原档路径。以下步骤在同一个 shell 中运行。

```sh
review=$(mktemp -d) || exit 1
cp index.csr "$review/upgrade.csr"
meros-repo-index query --state "$review/upgrade.csr" summary
meros-repo-index check --state "$review/upgrade.csr"
```

若有 `drift:`，请核对检出版本、任务清单和测试入口。可以先在新文件上建档，分别[导出两份 JSON](export.md) 进行比较。若出现其他错误，先阅读[诊断与恢复](diagnostics.md)。

确认接受当前工作树后再更新副本。

```sh
meros-repo-index update --state "$review/upgrade.csr"
meros-repo-index check --state "$review/upgrade.csr"
meros-repo-index query --state "$review/upgrade.csr" checks
```

核对通过后将 `--state` 指向新副本。保留原件，回退时可直接切回。临时目录不适合长期存放，请把需要保留的副本移到自己的持久目录。

- 只改规范标题时，实体、标题事实和相关关系保留编号。已有快照无变化时，修订号和文件均不变。首次扫描空工作区也会创建快照。
- `check` 发现重复键时，`update` 会保留最早的编号，修复指向重复实体的关系。推导依据失效时会从直接关系重新推导。只在对应检出上处理副本。
- 可以查询含扩展关系、Scope 或非观察实体和事实的快照。`check` 会报告不兼容，`update` 和 `merge` 会拒绝写入，避免丢失扩展内容。
- 恢复时会核对四种关系的声明，包括角色、端点类型、数量和传递方向。声明有误时，即使没有记录也可能无法读取。保留原档，尝试备份或另名重建。

### 回退前可以参考哪些验证

用 0.2.4 为 Meros v0.4.5 建档，再用 0.3.0 将副本更新到 Meros v0.4.6。旧版能检查更新后的快照。两版分别读取原档、升级副本和两份各自新建的 v0.4.6 索引，四份档案各自的八项查询（摘要、规范、检查、实体和四种关系）以及 JSON 导出均一致。两份新建索引的 CSR 也逐字节一致。其他输入仍建议先在副本上核对。

## 合并同一工作区的两份观察

先确认两份输入的来源、版本和用途。例如，两次局部扫描各自只包含一部分规范，合并可以保留两边的记录。若一个分支删掉了依赖而另一个分支仍保留它，合并后依赖依旧存在。想精确反映当前分支时用 `update`。

下面只用[首页示例](../README.md#在空目录复现)的原件和[上一步](#用副本升级)中内容相同的副本。若真实旧档和副本的版本或标题不同，请先查下表，不要直接合并。`merge` 只在已有目录中创建新文件，需要文件系统支持硬链接。

```sh
meros-repo-index merge index.csr "$review/upgrade.csr" --out "$review/combined.csr"
meros-repo-index query --state "$review/combined.csr" relations index.depends_on
meros-repo-index check --state "$review/combined.csr"
```

示例应显示 `merged out=` 开头的回执。这个包没有工作区内依赖，关系查询会显示 `(no relations)`，最后的检查应成功。

| 对象 | 识别同一项的依据 | 同一项出现何种差异会中止 |
| --- | --- | --- |
| 实体 | 类型、名称 | 相对路径不同 |
| 事实 | 主体、属性 | 值不同，例如包版本不同 |
| 直接关系 | 关系名、每个具名角色绑定的实体键 | 来源标记不同 |

合并在两个输入中[分别解析编号](model.md#为什么合并时不能照抄编号)。单份输入有重复实体键或事实键时会拒绝合并。相同端点、角色和来源的平行直接关系会合成一条。若要区分每次记录，请保留并查询原档。

新快照重新分配编号，重新推导间接依赖。如果一边观察到直接依赖，另一边只推导出同一依赖，结果会保留直接记录。冲突不会修改输入或创建输出，见[冲突复现](diagnostics.md#复现两份快照冲突)。

## 文件写入边界

`update` 和 `export-json` 在目标目录独占创建临时文件，写入并同步后再替换目标。导出拒绝覆盖输入快照，Unix 上也会检查硬链接。`merge` 在临时文件准备好后通过硬链接创建新目标，并尝试移除临时文件。若收到 `outcome=unknown`，先[检查目标](diagnostics.md#先看操作结果)，再决定如何处理。
