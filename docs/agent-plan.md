# Agent 操作层方案：让 AI 基于扫描结果提出预删除方案

> 状态：设计中 → 分节点实施
> 关联文档：[protocol.md](protocol.md)、[insights.md](insights.md)、[manage.md](manage.md)、[filter-syntax.md](filter-syntax.md)、[settings 相关](../crates/sk-core/src/settings/registry.rs)

## 1. 目标

让 AI 客户端读懂磁盘扫描结果，**提出预删除内容方案清单，并附上原因与类别**，且只能把内容放入「删除篮」（待删除区），**没有删除执行权限**。

两条入口共用同一套工具层与权限白名单：

1. **应用内 Agent**：用户在「设置 › Agent」填自己的 LLM API（endpoint / key / model），在 Agent 面板对话，AI 直接操作软件。
2. **MCP stdio**：`spaceknife-cli mcp` 暴露同一工具注册表给外部 MCP 客户端。

## 2. 权限模型（三层）

| 层 | 约束 |
|---|---|
| 工具白名单 | Agent 工具层只注册 `READ` 与 `BASKET_ADD`；`basket.execute` / `ops.*` / `delete_permanently` 根本不注册，幻觉调用返回「工具不存在」 |
| 入篮保护 | `Basket::add`（`crates/sk-core/src/ops/basket.rs:722`）在 `basket.rs:1233,1316` 与 `Inner::status`（`:1579`）用 `ops/paths.rs` 保护规则拒绝系统目录、程序目录、卷根、SpaceKnife 自身等 |
| 执行归用户 | `basket.execute` 的 `confirm`+`rev`（`ops.rs:208-245`）、move-to-trash 永不永久删除（`ops/trash.rs:1-25`）、永久删除 5 秒撤销窗口（`ops_service.rs:37-38`）全部不对 AI 开放 |

`basket.add` 只改内存暂存、可被 `basket.clear` 清空、完全不落盘（`methods.rs:284-285`），这是「只给入篮权限」安全的根本原因。

## 3. 架构

```
用户填写 API(endpoint/key/model) ──> Settings › Agent（密钥单独私有文件）
                                          │
        ┌─────────────────────────────────┴──────────────────────────────┐
        │ 应用内 Agent 面板                    MCP stdio（外部 AI 客户端） │
        │ agent.ask 协议 + agent.chunk 事件    spaceknife-cli mcp          │
        └──────────────┬──────────────────────────────┬───────────────────┘
                       └──────────> 共享 Agent 工具层 <──┘
                                   crates/sk-core/src/agent/
        ┌──────────────────────────────┼──────────────────────────────┐
   snapshot::load_with         filter engine / insights::match_node   Basket::add
   class_index / TagStore::of  export                                  （唯一写）
        └──────────────────────────────┴──────────────────────────────┘
                                  ↓
                        .sks 快照 / 删除篮（只读来源）
```

## 4. 共享工具层（8 个工具）

| 工具 | 类型 | 参数 | 底层复用 |
|---|---|---|---|
| `list_snapshots` | 读 | `root?` | `snapshot::read_header()` |
| `open_scan` | 读 | `snapshot` | `snapshot::load_with()` |
| `scan_summary` | 读 | `scan_id` | `NodeView`、`Header.stats` |
| `browse_children` | 读 | `scan_id, path?/node?, offset, limit` | `NodeView.parent` 链 |
| `find_files` | 读 | `scan_id, filter`(SKF), sort, limit | `sk_core::filter::engine` |
| `find_by_path` | 读 | `scan_id, path` | 路径→节点 |
| `inspect_node` | 读 | `scan_id, node/path` | `insights::match_node`（`insights/mod.rs:1357`）+ `class_index`（`summary.rs:236`）+ `TagStore::of`（`tags.rs:179`） |
| `basket_add` | 写（唯一） | `scan_id, nodes/paths, generation?` | `Basket::add`（`basket.rs:722`），经 `OpsService` 同款 u32→i64 映射与 generation 校验（`ops_service.rs:377-449`） |

`inspect_node` 是「理由 + 类别」的事实来源，一次返回：

- `class` / `class_name`：来自 10 类内置分类（`sk-protocol/src/classes.rs:24`）或用户自定义 `classes.json`；
- `tag`：来自 `TagStore`，含继承语义；
- `insight`：`{ title, reason, note, cleanup, command, kind }`（`insights/mod.rs:104-122`）；
- `cleanup ∈ Safe/Tool/Review/Keep`、`command` **只展示不执行**（`mod.rs:116`）。

默认策略：`cleanup=Safe` 才自动入篮；`Tool/Review/Keep` 只列理由不入篮（可配置）。

## 5. 提案数据结构

新增 `crates/sk-protocol/src/agent.rs`，定义 `ProposalItem`：

```
{ path, name, size, alloc, class_id, class_name, tag,
  reason, note, cleanup, command,   // 来自 insights
  confidence,                        // Safe=高 / Tool=中 / Review,Keep=不建议
  staged: bool,                      // 是否已入篮
  refuse_reason? }                   // 保护路径等拒绝原因
```

现有协议没有 proposal 类型，导出模板也不含 `reason/class/tag` tag（`export/template.rs:186-229`），所以需要新类型；复用 `ChangeItem.reason`（`compare.rs:210`）只够存短 note，不够用。

## 6. 关键实现落点

**配置（Settings › Agent）**
- `crates/sk-protocol/src/settings.rs:18` 加 `SettingCategory::Agent`；
- `crates/sk-core/src/settings/registry.rs:138+` 加 5 个 Spec：`agent.enabled`(Switch)、`agent.endpoint`(Text)、`agent.model`(Text)、`agent.permission`(Segmented，默认 `basket-add-only`)、`agent.api_key`（不进普通设置）；
- 前端 `apps/desktop/app/state/store.ts:92` 的 `SETTINGS_PAGES`、`apps/desktop/app/lib/settingsPages.ts:13-110` 的 `PAGES/GROUPS` 加页；`SettingControl.vue:133` 的 `maxlength="64"` 对 endpoint/key 不够，Agent 页写专用组件。

**API key 不按明文设置项处理**：`settings.json` 是明文 JSON（`settings/mod.rs:1-7`）。参照 `serve.rs:139-184` 的私有文件范式（0700 目录、0600 文件、`O_NOFOLLOW`、原子写），另存 `config_dir()/agent.json`，只给后端读，绝不下发前端。

**LLM 调用放后端**：复用 `crates/sk-core/Cargo.toml:34` 的 ureq 3，照搬 `update/mod.rs:1280-1310` 的 TLS（`RootCerts::PlatformVerifier`）与代理（含 `NO_PROXY`）构建方式，改成 POST JSON + tools。前端直连会被 Tauri CSP 拦（`tauri.conf.json:17-29`）且泄露 key，不走那条路。

**协议与方法**
- `crates/sk-protocol/src/methods.rs` 加 `agent.ask` / `agent.cancel`，事件 `agent.chunk`（参照 `:366-371` 的事件声明）；
- `crates/sk-server/src/handlers/agent.rs`（仿 `handlers/settings.rs:63-85`）持有工具循环：LLM 返回 `tool_calls` → 工具层执行（白名单校验）→ 结果回填 LLM → 最多 N 轮；`agent.chunk` 推流式文本；
- 重生成 `generated/protocol.ts` + `protocol.schema.json` 并同步 `apps/desktop/app/protocol/generated.ts`（`sk-protocol/README.md:9-20`）。

**前端面板**
- `store.ts:44` 的 `TabKind` 加 `"agent"`；`actions.ts` 加 `openAgentTab()`（仿 `openMachineTab` `:613-618`）；`TitleBar.vue:100-143` 加入口；`AppShell.vue:50-54` 加 `<AgentPage>`；消息状态放新 `state/agent.ts`。
- 展示：提案列表按类别分组，每条显示路径/大小/原因/置信度/「已入篮」标记；底部汇总「已暂存 N 项、可释放 X」，并提示**删除需用户自行在删除篮执行**。

**MCP 入口**：`crates/sk-server/src/cli/mcp/transport.rs`（JSON-RPC 握手）+ `tools.rs`（把同一工具注册表映射成 MCP tools）。权限与面板完全一致。

**i18n**：设置名/描述进 `crates/sk-core/locales/en/settings.json`；页名/页注进 `apps/desktop/app/locales/en/pages.json`；面板文案新建 `apps/desktop/app/locales/en/agent.json`（`import.meta.glob` 自动合并）；补 `tools/i18n_check.mjs` 检查。

## 7. 安全要点

- **提示注入**：LLM 输出只是「工具调用意图」，所有参数在服务端校验；路径规范化 + 保护规则由 `Basket::add` 兜底；`command` 字段纯展示。
- **工具越权**：执行器按白名单派发，`basket.execute`/`basket.remove`/`basket.clear` 对 Agent 均不可用（用户仍可在 UI 操作）。
- **key 与网络**：只接受 `http(s)` endpoint，超时与 TLS 复用更新检查；key 仅存私有文件、仅后端可读；不随任何 RPC 返回。
- **可审计**：`basket.changed` 广播所有会话（`methods.rs:368`），AI 的每次入篮都体现在删除篮 UI 中，用户可见可撤销。

## 8. 分节点实施清单（每完成一个节点更新本文档并 commit）

- [x] **节点 1**：`crates/sk-core/src/agent/` 工具层骨架 —— 工具枚举、schema、执行器白名单；7 个读工具 + `basket_add`；用现有 `.sks` 与 insights 规则验证 `inspect_node` 的理由/类别来源正确。

  - 已落地：`agent/mod.rs`（`AgentContext`：`list_snapshots`/`open_scan`/`get_scan`/`close_scan`，共享 `Basket`）、`agent/tools.rs`（`Tool` 枚举 8 项、OpenAI function schema、`dispatch` 白名单）、`agent/ops.rs`（8 个工具实现）、`sk-core/src/lib.rs` 注册模块。
  - 权限：`Tool::is_write()` 仅 `BasketAdd` 为真；执行器不注册 `basket.execute` / `ops.*` / `delete_permanently`。`basket_add` 先校验可选 `generation`，再走 `Basket::add`（保护路径由 basket 兜底）。
  - 理由/类别：`inspect_node` 调 `insights::match_node` 取 `title/reason/note/cleanup/command`，调 `ClassMap::active()` 取用户自定义分类；`command` 只作为字段返回，不执行。
  - 已知边界（后续节点补）：① 文件夹归类（folder classes）暂未计入，仅按扩展名；② 标签通过可选 `tags_file` 参数读取，节点 3 接服务端时自动传入真实标签文件路径；③ `find_files` 传 `folder_classes: None`、`tags: None`，即按 SKF 的条件子集评估。
  - 验证方式（由用户执行）：`cargo check -p sk-core`。
- [x] **节点 2**：协议类型与配置 —— `sk-protocol/src/agent.rs`（`ProposalItem` 等）、`methods.rs` 加 `agent.ask`/`agent.cancel` + `agent.chunk` 事件、`settings.rs` 加 `Agent` category、registry 加 4 个 Spec、重生成 TS/Schema。

  - 已落地：`sk-protocol/src/agent.rs`（`ProposalItem`、`AgentAskParams`、`AgentAskResult`、`AgentCancelParams`、`AgentChunkEvent` 及 Validate）、`sk-protocol/src/lib.rs` 注册、`methods.rs` 注册 2 方法 + 1 事件、`settings.rs` 加 `Agent` 分类、`sk-core/src/settings/registry.rs` 加 `agent.enabled/endpoint/model/permission` 四个 Spec。
  - 密钥 `agent.api_key` **故意不进 registry**：它不能按明文落进 `settings.json`，留待节点 3 用私有文件存取。
  - `agent.permission` 目前只有一个可选项 `basket-add-only`，作为不可绕过的固定值展示，不给 AI 提权入口。
  - 待用户执行（生成物未在本次改动中重跑）：`cargo run -p sk-protocol --bin gen-ts` 与 `cargo run -p sk-protocol --bin gen-ts -- --schema <文件>`，再把生成的 TS 同步到 `apps/desktop/app/protocol/generated.ts`；验证 `cargo check -p sk-protocol -p sk-core`。
- [x] **节点 3**：后端 handler 与 LLM 调用 —— `crates/sk-server/src/handlers/agent.rs` 工具循环、`crates/sk-core/src/agent/llm.rs`（ureq POST + tools，先非流式）、私有 `agent.json` 密钥存取、`agent.ask`/`agent.cancel` 注册。

  - 已落地：`sk-core/src/agent/credentials.rs`（`config_dir()/agent.json`，Unix 0600 临时文件 + 原子重命名，不进 `settings.json`）、`sk-core/src/agent/llm.rs`（OpenAI 兼容 `/chat/completions`，ureq 3 POST + tools，`check_endpoint` 只允许 http(s)）、`sk-server/src/handlers/agent.rs`（最多 8 轮工具循环，收集 `inspect_node` 结果为 `ProposalItem`，`agent.chunk` 广播，`agent.cancel` 用 oneshot 中断）、`handlers/mod.rs` 注册。
  - 权限三重保障：系统提示词声明「只能入篮」；`Tool::parse` 只认 8 个工具；服务端从未注册 `basket.execute`，`agent.*` handler 也拿不到删除执行入口。入篮仍由 `Basket::add` 的保护路径兜底。
  - 当前为非流式：LLM 一次性返回，最终文本经 `agent.chunk` 分次推给前端（`done=true` 收尾）；SSE 留到节点 6。
  - 已知边界（后续节点补）：① Windows 上密钥文件未设私有 DACL（仅 Unix 0600），可在打包阶段补；② 提案的 `staged` 通过 `Basket::contains(path)` 回填；③ 未传 `scan_id` 时 AI 只能用 `list_snapshots`/`open_scan` 自行打开快照。
  - 验证方式（由用户执行）：`cargo check -p sk-core -p sk-server`。
- [x] **节点 4**：应用内 Agent 面板 —— `TabKind`/`actions`/`TitleBar`/`AppShell`/`state/agent.ts`/`AgentPage.vue`、设置页与专用组件、i18n 词条。

  - 已落地：`store.ts`（`TabKind` 加 `agent`、`SETTINGS_PAGES` 加 `agent`）、`actions.ts` 加 `openAgentTab()`、`TitleBar.vue` 入口按钮与图标、`AppShell.vue` 分发、`state/agent.ts`（本地类型 + `agent.ask`/`agent.cancel` 的流式状态）、`AgentPage.vue`（对话区、按类别分组的提案列表、入篮数/可释放量汇总、删除需手动确认的提示）、`settingsPages.ts` 加页、`locales/en/agent.json` 与 `sk-core/locales/en/settings.json` 英文词条。
  - 提案列表展示路径、占用、置信度、insights 理由与清理命令，并标注「已入篮」；`command` 明确标注「仅展示，不会执行」。
  - 因协议生成物尚未重生成，`state/agent.ts` 用显式类型转换调用 `agent.ask` / `agent.chunk`；生成物更新后可换成 `Methods` 强类型。
  - 已知边界（后续节点补）：① `SettingControl.vue` 的文本框 `maxlength=64` 对很长的 endpoint 不够，未改（避免影响其它设置）；② 未做专用密钥输入组件，密钥仍由节点 3 的私有文件接口管理，设置页只暴露 enabled/endpoint/model/permission。
  - 验证方式（由用户执行）：重生成协议 TS 后 `pnpm -C apps/desktop typecheck`，以及 `node tools/i18n_check.mjs --area all`。
- [x] **节点 5**：MCP stdio 入口 —— `crates/sk-server/src/cli/mcp.rs`（单文件实现 transport + tools），映射同一工具注册表，权限同面板。

  - 已落地：`spaceknife-cli mcp`，stdin 一行一条 JSON-RPC，stdout 只写 JSON-RPC；支持 `initialize`（MCP 2024-11-05 tools 子集）、`ping`、`tools/list`、`tools/call`、`notifications/initialized`；工具错误以 `isError` 结果返回。
  - 共用 `sk_core::agent` 的工具注册表与白名单：8 个工具，唯一写操作 `basket_add`，没有 `basket.execute`。
  - 已知边界（后续节点补）：MCP server 是独立进程，其删除篮是进程内实例，**不会出现在正在运行的应用窗口的删除篮里**；若需要共享，节点 6 可改为经 WebSocket 连到 `spaceknife-cli serve` 再调 `basket.add`。
  - 验证方式（由用户执行）：`cargo check -p sk-server`，然后用 MCP 客户端连接 `spaceknife-cli mcp` 发 `tools/list`。
- [ ] **节点 6（Phase 2）**：SSE 流式、提案导出报告、`basket_view`、基于 W6 快照对比的「增长项」提案。

## 9. 验收

AI 能回答「这块盘能清理什么、为什么、属于哪类」，并把高置信项放进删除篮；全程无法触发任何真实删除；删除篮内容与提案一一对应，用户手动执行删除。

## 10. 待确认（沿用对话中的 4 个问题）

1. 默认入篮策略：`cleanup=Safe` 自动入篮、`Review/Keep` 只列理由 —— 可接受？
2. 标签权限：按「AI 只有入篮权限」，AI 不写标签（`view.tag`），标签只作读取输入 —— 是否要放开？
3. 两入口关系：MCP stdio 是否也获得 `basket_add`（当前按与应用内 Agent 完全同权设计）？
4. LLM 协议：按 OpenAI 兼容 `/chat/completions`（tools function calling）实现即可？
