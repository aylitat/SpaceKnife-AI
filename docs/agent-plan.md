# Agent 操作层方案：让 AI 基于扫描结果提出预删除方案

> 状态：节点 1–4 与节点 6（6.1–6.4）全部完成；每个节点均已 commit。节点 1–4 已由用户确认编译运行正常，节点 6 待用户跑 `cargo check` 验证。
> 补充修复：① 密钥此前只存私有文件、前端无输入入口（AI 助手无 key 不可用）；已加 `agent.set_key`/`has_key`/`clear_key` 协议方法与设置页 `AgentKey.vue` 密码输入框，密钥仍不回传。② 独立 AI 助手标签拿不到 `scanId`（问"删除篮里有什么"答非所问、状态栏显示"尚未扫描"）；已将 AI 助手迁入**扫描页右侧边栏**（工具栏 AI 按钮切换，与删除篮互斥），`AgentPage` 接受 `scanId` prop 用当前扫描；独立标签暂留。
> 关联文档：[protocol.md](protocol.md)、[insights.md](insights.md)、[manage.md](manage.md)、[filter-syntax.md](filter-syntax.md)、[settings 相关](../crates/sk-core/src/settings/registry.rs)

## 0. 铁律（开发前必读）

1. **只在软件内实现 Agent**。用户填自己的 LLM API，在软件内的 Agent 面板对话，AI 直接操作软件。**不做 MCP、不做任何外部进程入口**（`spaceknife-cli mcp` 曾误做，已删除，见节点 5）。
2. **严格按第 8 节的节点清单开发**。新功能若不在清单里，先更新本文档、再动手；不擅自加功能或入口。
3. **每完成一个节点，更新本文档并 commit**。
4. **权限边界不可破**：AI 只能把内容放入删除篮（`basket.add`），永远不能执行删除（`basket.execute`）或清空/移除篮中内容。

## 1. 目标

让 AI 读懂磁盘扫描结果，**提出预删除内容方案清单，并附上原因与类别**，且只能把内容放入「删除篮」（待删除区），**没有删除执行权限**。

入口只有一个：用户在「设置 › Agent」填自己的 LLM API（endpoint / key / model），在软件内的 Agent 面板对话。

## 2. 权限模型（三层）

| 层 | 约束 |
|---|---|
| 工具白名单 | Agent 工具层只注册 `READ` 与 `BASKET_ADD`；`basket.execute` / `ops.*` / `delete_permanently` 根本不注册，幻觉调用返回「工具不存在」 |
| 入篮保护 | `Basket::add`（`crates/sk-core/src/ops/basket.rs:722`）在 `basket.rs:1233,1316` 与 `Inner::status`（`:1579`）用 `ops/paths.rs` 保护规则拒绝系统目录、程序目录、卷根、SpaceKnife 自身等 |
| 执行归用户 | `basket.execute` 的 `confirm`+`rev`（`ops.rs:208-245`）、move-to-trash 永不永久删除（`ops/trash.rs:1-25`）、永久删除 5 秒撤销窗口（`ops_service.rs:37-38`）全部不对 AI 开放 |

`basket.add` 只改内存暂存、可被 `basket.clear` 清空、完全不落盘（`methods.rs:284-285`），这是「只给入篮权限」安全的根本原因。

## 3. 架构

```
用户填写 API(endpoint/key/model) ──> 设置 › Agent（密钥单独私有文件）
                                          │
                            软件内 Agent 面板（AI 助手标签页）
                            agent.ask 请求 + agent.chunk 事件
                                          │
                                          ↓
                              Agent 工具层 crates/sk-core/src/agent/
                       ┌────────────────────┼────────────────────┐
                  snapshot::load_with  filter/insights/class   Basket::add
                  TagStore::of         （理由与类别的来源）      （唯一写）
                       └────────────────────┼────────────────────┘
                                          ↓
                        .sks 快照 / 删除篮（应用内共享实例）
```

## 4. 工具层（当前 10 个工具）

| 工具 | 类型 | 参数 | 底层复用 |
|---|---|---|---|
| `list_snapshots` | 读 | `root?` | `snapshot::read_header()` |
| `open_scan` | 读 | `snapshot` | `snapshot::load_with()` |
| `scan_summary` | 读 | `scan_id` | `NodeView`、`Header.stats` |
| `browse_children` | 读 | `scan_id, path?/node?, offset, limit` | `NodeView.parent` 链 |
| `find_files` | 读 | `scan_id, filter`(SKF), sort, limit | `sk_core::filter::engine` |
| `find_by_path` | 读 | `scan_id, path` | 路径→节点 |
| `inspect_node` | 读 | `scan_id, node/path` | `insights::match_node` + `ClassMap` + `TagStore::of` |
| `basket_view` | 读 | 无 | `Basket::items()` / `freeable()` |
| `compare_growth` | 读 | `base, target, limit?` | `sk_core::diff::compare_with` + `changes(Direction::Grow, ...)` |
| `basket_add` | 写（唯一） | `scan_id, nodes, generation?` | `Basket::add`（`basket.rs:722`） |

`basket_view` / `compare_growth` 均为节点 6 新增的只读工具（见 6.1 / 6.4）。

`inspect_node` 是「理由 + 类别」的事实来源，一次返回：

- `class` / `class_name`：来自 10 类内置分类（`sk-protocol/src/classes.rs:24`）或用户自定义 `classes.json`；
- `tag`：来自 `TagStore`，含继承语义；
- `insight`：`{ title, reason, note, cleanup, command, kind }`（`insights/mod.rs:104-122`）；
- `cleanup ∈ Safe/Tool/Review/Keep`、`command` **只展示不执行**（`mod.rs:116`）。

默认策略：`cleanup=Safe` 才自动入篮；`Tool/Review/Keep` 只列理由不入篮。

## 5. 提案数据结构

`crates/sk-protocol/src/agent.rs` 定义 `ProposalItem`：

```
{ path, name, size, alloc, class_id, class_name, tag,
  reason, note, cleanup, command,   // 来自 insights
  confidence,                        // Safe=高 / Tool=中 / Review,Keep=不建议
  staged: bool,                      // 是否已入篮
  refuse_reason? }                   // 保护路径等拒绝原因
```

现有协议没有 proposal 类型，导出模板也不含 `reason/class/tag` tag（`export/template.rs:186-229`），所以需要这个新类型。

## 6. 关键实现落点（已完成，备查）

- 配置：`sk-protocol/src/settings.rs` 加 `SettingCategory::Agent`；`sk-core/src/settings/registry.rs` 加 4 个 Spec（`agent.enabled/endpoint/model/permission`）；前端 `store.ts`/`settingsPages.ts` 加页。
- API key：单独存 `config_dir()/agent.json`（Unix 0600 临时文件 + 原子重命名），不进 `settings.json`、不随 `settings.get` 下发。前端通过 `agent.set_key` / `agent.has_key` / `agent.clear_key` 三个协议方法管理（见下）：`has_key` 只回布尔值，密钥绝不回传。设置页 `AgentKey.vue` 提供密码输入框 + 保存/清除按钮。
- LLM 调用放后端：`sk-core/src/agent/llm.rs` 用 ureq 3 POST `/chat/completions` + tools。
- 协议：`agent.ask`/`agent.cancel` 方法 + `agent.chunk` 事件（`sk-protocol/src/methods.rs`）。
- handler：`sk-server/src/handlers/agent.rs` 工具循环（最多 8 轮），收集提案，广播 `agent.chunk`。
- 前端面板：`AgentPage.vue`、`state/agent.ts`；提案按类别分组，展示路径/大小/原因/置信度/已入篮标记；底部汇总暂存项与可释放量。
- i18n：`crates/sk-core/locales/en/settings.json`、`apps/desktop/app/locales/en/agent.json`。

## 7. 安全要点

- **提示注入**：LLM 输出只是「工具调用意图」，所有参数在服务端校验；路径规范化 + 保护规则由 `Basket::add` 兜底；`command` 字段纯展示。
- **工具越权**：执行器按白名单派发，`basket.execute`/`basket.remove`/`basket.clear` 对 Agent 均不可用（用户仍可在 UI 操作）。
- **key 与网络**：只接受 `http(s)` endpoint，超时与 TLS 复用更新检查；key 仅存私有文件、仅后端可读。
- **可审计**：`basket.changed` 广播所有会话（`methods.rs:368`），AI 的每次入篮都体现在删除篮 UI 中，用户可见可撤销。

## 8. 分节点实施清单（每完成一个节点更新本文档并 commit）

### 已完成并验证

- [x] **节点 1**：工具层骨架 —— `sk-core/src/agent/`：`Tool` 枚举、function schema、`dispatch` 白名单、8 个工具实现、`AgentContext`。权限：`Tool::is_write()` 仅 `BasketAdd`。
- [x] **节点 2**：协议类型与配置 —— `sk-protocol/src/agent.rs`（`ProposalItem` 等）、`agent.ask`/`agent.cancel`/`agent.chunk`、`SettingCategory::Agent`、4 个 Spec。
- [x] **节点 3**：后端 handler 与 LLM 调用 —— `handlers/agent.rs` 工具循环、`agent/llm.rs`（ureq POST）、`credentials.rs` 私有密钥、`agent.ask`/`agent.cancel` 注册。非流式（一次性返回后分块推 `agent.chunk`）。
- [x] **节点 4**：应用内 Agent 面板 —— `TabKind`/`actions`/`TitleBar`/`AppShell`/`state/agent.ts`/`AgentPage.vue`、设置页、i18n 词条。
- [x] **节点 5（已取消）**：原 MCP stdio 入口。用户明确要求只在软件内实现，已删除 `crates/sk-server/src/cli/mcp.rs` 及 CLI 注册，不留任何外部进程入口。

### 编译修复（已完成）

- `b98979b`：修 `sk-core` 8 个编译错误 —— 去掉 `llm.rs` 多余的 `schemars` 导入/derive；ureq `Config.build().into()` 转 `Agent`；`ops.rs` 三处 `sort_by` 闭包解引用 `*a`/`*b`。
- `089648c`：修 `sk-server` 1 个编译错误 —— static 的 `HashMap` 用 `LazyLock` 包裹（`HashMap::new()` 非 const fn）。
- 用户已确认：`pnpm tauri dev` **编译运行正常**。

### 待开发（节点 6，严格按下列子任务顺序，不扩项）

- [x] **6.1 `basket_view` 只读工具**：让 AI 看到删除篮里已暂存的内容，避免重复入篮、能回答「篮里有什么」。
  - 已落地：`agent/tools.rs`（`Tool` 加 `BasketView`、`ALL` 9 项、`name`/`schema`/`dispatch` 分支）、`agent/ops.rs`（`basket_view` 读 `Basket::items()`，返回 id/path/name/kind/size/alloc/files/dirs/volume/status/note/rev 与 freeable，`kind`/`status` 用 `format!("{:?}").to_lowercase()`）。仍是只读，不碰 `basket.execute`。
  - 验证（由用户执行）：`cargo check -p sk-core -p sk-server`；对话中问「删除篮里有什么」能返回已暂存项。
- [x] **6.2 真 SSE 流式**：把当前「一次性返回后分块推」改成 LLM 逐 token 边生成边推 `agent.chunk`，前端 `streaming` 实时显示。
  - 已落地：`agent/llm.rs` 抽出 `agent()` builder，新增 `turn_stream`（请求 `stream: true`，`BufReader::lines()` 解析 `data:` 事件，delta.content 累积回调，tool_calls 按 index 累积 id/name/arguments，遇 `[DONE]` 结束）；`turn` 保留为一次性路径。`handlers/agent.rs` 的 `run_agent` 改调 `turn_stream`，回调里广播 `done=false`，流结束后广播 `done=true`。前端 `state/agent.ts` 的 `streaming.value` 本就按累积文本覆盖，无需改。
  - 验证（由用户执行）：`cargo check -p sk-core -p sk-server`；对话时文本逐段出现，工具轮次结束后 `done=true`。
- [x] **6.3 提案导出报告**：把 `ProposalItem` 列表导出成 CSV / JSON / HTML。
  - 已落地：`sk-protocol/src/agent.rs` 加 `AgentExportParams`（proposals/format/path）+ `AgentExportResult`，`methods.rs` 加 `agent.export`；`sk-core/src/agent/export.rs` 实现 `write_proposals`（CSV 带 BOM/CRLF、JSON 数组、HTML 自包含报告，列专门针对提案：路径/大小/类别/标签/建议/理由/命令；不含删除执行信息）；`handlers/agent.rs` 注册 `agent.export`（写入放 `compute::blocking`）。前端 `state/agent.ts` 加 `exportReport`，`AgentPage.vue` 提案区加格式下拉 + 导出按钮，复用 `window.sk.dialog.saveFile` / `showItemInFolder`；`locales/en/agent.json` 补词条。
  - 导出列与文件树导出（`CSV_COLUMNS` 12 列）分开，提案理由/类别专门成列。
  - 验证（由用户执行）：`cargo check -p sk-core -p sk-protocol -p sk-server`；Agent 面板导出 HTML/CSV/JSON，检查内容含路径、大小、类别、理由，且不含删除执行操作。
- [x] **6.4 基于快照对比的「增长项」提案**：让 AI 用 W6 对比数据找出增长最多的项作为清理候选。
  - 已落地：新增第 10 个只读工具 `compare_growth`（`tools.rs` 注册表/`name`/`schema`/`dispatch`，`ops.rs` 实现）。实现走进程内 `sk_core::diff::compare_with(base.read(), target.read(), CompareOptions::default())`，再 `tree.changes(Direction::Grow, limit, 0, None, DOMINANT, MINOR)` 取全局增长项（按增长量降序），每项带绝对路径、kind/status、growth/delta、变化前后大小、members 与 insights 理由（`active_rules().match_path`）。两个快照路径来自 `list_snapshots`。
  - 入篮仍是两步：`compare_growth` 给出路径 → AI 用 `find_by_path` 在目标扫描里定位 live 节点 id → `basket_add`。对比单元的 `node` 是 change-tree 编号，不能直接当 live id，故不直接入篮。
  - 只读，不碰 `basket.execute`。
  - 验证（由用户执行）：`cargo check -p sk-core -p sk-server`；对话中给两个快照路径，AI 列出增长项与理由；对其中一项用 `find_by_path` + `basket_add` 入篮。

## 9. 验收

AI 能回答「这块盘能清理什么、为什么、属于哪类」，并把高置信项放进删除篮；全程无法触发任何真实删除；删除篮内容与提案一一对应，用户手动执行删除。

## 10. 待确认（不影响当前开发）

1. 默认入篮策略：`cleanup=Safe` 自动入篮、`Review/Keep` 只列理由 —— 沿用当前实现（可接受？）。
2. 标签权限：按「AI 只有入篮权限」，AI 不写标签（`view.tag`），标签只作读取输入 —— 是否要放开？
3. LLM 协议：按 OpenAI 兼容 `/chat/completions`（tools function calling）实现 —— 沿用当前实现。
