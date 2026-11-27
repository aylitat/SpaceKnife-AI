// AI 助手的会话状态与请求（docs/agent-plan.md §6）。协议生成物尚未重生成，这里用本地类型，
// 通过显式转换调用 agent.ask / agent.chunk，等生成物更新后可换成 Methods 类型。
// 会话持久化在 localStorage：一问一答保留，「新会话」只是开新一页，旧会话可在历史里找回。

import { computed, ref, watch } from "vue";

import { client } from "@/state/actions";

/** 一条预删除提案（与 sk-protocol/src/agent.rs 的 ProposalItem 对应）。 */
export interface AgentProposal {
  node: number | null;
  generation: number | null;
  path: string;
  name: string;
  size: number;
  alloc: number;
  class_id: string;
  class_name: string;
  tag: string | null;
  reason: string;
  note: string;
  cleanup: string;
  command: string;
  confidence: string;
  staged: boolean;
  refuse_reason: string | null;
}

/** 一次提问的完整结果。 */
export interface AgentAnswer {
  text: string;
  proposals: AgentProposal[];
  staged: number;
  freeable: number;
}

/** 一条对话消息；助手消息可附带本轮识别出的提案卡片。 */
export interface AgentMessage {
  role: "user" | "assistant";
  text: string;
  proposals?: AgentProposal[];
  error?: boolean;
  time: number;
}

/** 一个会话（绑定扫描，便于从历史找回）。 */
export interface AgentSession {
  id: string;
  title: string;
  scanId: string | null;
  updated: number;
  messages: AgentMessage[];
}

const STORE_KEY = "sk.agent.sessions.v1";
const MAX_SESSIONS = 50;

/** 从 localStorage 读取会话列表；损坏时返回空列表。 */
function load(): AgentSession[] {
  try {
    const raw = localStorage.getItem(STORE_KEY);
    const list = raw ? (JSON.parse(raw) as AgentSession[]) : [];
    return Array.isArray(list) ? list : [];
  } catch {
    return [];
  }
}

const sessions = ref<AgentSession[]>(load());
const currentId = ref<string>(sessions.value[0]?.id ?? "");
const streaming = ref("");
const busy = ref(false);
const error = ref("");

watch(
  sessions,
  (list) => {
    try {
      localStorage.setItem(STORE_KEY, JSON.stringify(list.slice(0, MAX_SESSIONS)));
    } catch {
      /* 存储满时放弃持久化，不影响当前会话 */
    }
  },
  { deep: true },
);

/** 当前会话（没有则为 undefined）。 */
const current = computed(() => sessions.value.find((s) => s.id === currentId.value));
/** 当前会话的消息。 */
const messages = computed<AgentMessage[]>(() => current.value?.messages ?? []);

let sequence = 0;

/**
 * 取一个绑定了实例的方法，避免解构后丢失 this（方法内部用到 this.callRaw 等）。
 * 协议生成物尚未重生成，agent.* 方法不在 Methods 类型里，故用显式转换。
 */
function rpc<T extends (...args: never[]) => unknown>(name: "call" | "on" | "notify"): T {
  const instance = client();
  const method = (instance as unknown as Record<string, (...args: never[]) => unknown>)[name];
  return method.bind(instance) as T;
}

/** 新建一个空会话并设为当前。 */
function newSession(scanId?: string): AgentSession {
  const s: AgentSession = {
    id: `s-${Date.now().toString(36)}`,
    title: "",
    scanId: scanId ?? null,
    updated: Date.now(),
    messages: [],
  };
  sessions.value.unshift(s);
  currentId.value = s.id;
  return s;
}

/** 发起一次提问；带上当前会话的历史，流式文本通过 agent.chunk 更新。 */
async function ask(text: string, scanId?: string, node?: number): Promise<void> {
  if (busy.value || !text.trim()) return;
  const session = current.value ?? newSession(scanId);
  // 历史只发文本，不含卡片；本轮问题单独作为 text 发送。
  const history = session.messages
    .filter((m) => m.text && !m.error)
    .map((m) => ({ role: m.role, text: m.text + summarize(m.proposals) }));
  busy.value = true;
  error.value = "";
  streaming.value = "";
  session.messages.push({ role: "user", text, time: Date.now() });
  if (!session.title) session.title = text.slice(0, 40);
  if (scanId) session.scanId = scanId;
  session.updated = Date.now();
  const requestId = `agent-${++sequence}`;

  const on = rpc<(e: string, h: (p: unknown) => void) => () => void>("on");
  const call = rpc<(m: string, p: unknown) => Promise<unknown>>("call");
  let off = () => {};
  try {
    off = on("agent.chunk", (raw) => {
      const chunk = raw as { request_id: string; text: string; done: boolean };
      if (chunk.request_id === requestId) streaming.value = chunk.text;
    });
    const result = (await call("agent.ask", {
      text,
      scan_id: scanId ?? null,
      node: node ?? null,
      history,
    })) as AgentAnswer;
    session.messages.push({
      role: "assistant",
      text: result.text,
      proposals: result.proposals ?? [],
      time: Date.now(),
    });
  } catch (err) {
    error.value = String(err);
    session.messages.push({ role: "assistant", text: String(err), error: true, time: Date.now() });
  } finally {
    session.updated = Date.now();
    streaming.value = "";
    off();
    busy.value = false;
  }
}

/** 把上一轮的卡片压成文字附在历史里，让模型知道「这些」指哪些节点。 */
function summarize(list?: AgentProposal[]): string {
  if (!list?.length) return "";
  const lines = list.slice(0, 50).map((p) => `- node ${p.node ?? "?"}: ${p.path}`);
  return `\n（本轮识别的候选项）\n${lines.join("\n")}`;
}

/** 手动把若干卡片放入删除篮；返回成功加入的数量。 */
async function addToBasket(scanId: string, items: AgentProposal[]): Promise<number> {
  const nodes = items.filter((p) => p.node != null && !p.staged).map((p) => p.node as number);
  if (!nodes.length) return 0;
  const call = rpc<(m: string, p: unknown) => Promise<{ refused?: { path: string; reason: string }[] }>>("call");
  const r = await call("basket.add", { scan_id: scanId, nodes });
  const refused = new Map((r.refused ?? []).map((x) => [x.path, x.reason]));
  let n = 0;
  for (const p of items) {
    if (p.node == null || p.staged) continue;
    const reason = refused.get(p.path);
    if (reason) p.refuse_reason = reason;
    else {
      p.staged = true;
      n++;
    }
  }
  return n;
}

/** 是否已配置 API 密钥（只回布尔值，密钥本身不回传）。 */
async function hasKey(): Promise<boolean> {
  const call = rpc<(m: string, p: unknown) => Promise<{ has_key: boolean }>>("call");
  return (await call("agent.has_key", {})).has_key;
}

/** 保存 API 密钥（明文只在本次请求里传给后端私有文件）。 */
async function setKey(key: string): Promise<void> {
  const call = rpc<(m: string, p: unknown) => Promise<unknown>>("call");
  await call("agent.set_key", { key });
}

/** 清除已保存的 API 密钥。 */
async function clearKey(): Promise<void> {
  const call = rpc<(m: string, p: unknown) => Promise<unknown>>("call");
  await call("agent.clear_key", {});
}

/** 把指定提案导出成 CSV / JSON / HTML 文件（返回写入字节数）。 */
async function exportReport(list: AgentProposal[], format: string, path: string): Promise<number> {
  const call = rpc<(m: string, p: unknown) => Promise<{ bytes: number }>>("call");
  const r = await call("agent.export", { proposals: list, format, path });
  return r.bytes;
}

/** 取消正在进行的提问。 */
function cancel(): void {
  if (!busy.value) return;
  const notify = rpc<(m: string, p: unknown) => void>("notify");
  notify("agent.cancel", { request_id: `agent-${sequence}` });
}

/** 开始新会话（旧会话保留在历史中）。 */
function clear(): void {
  if (busy.value) return;
  error.value = "";
  if (current.value && !current.value.messages.length) return;
  newSession(current.value?.scanId ?? undefined);
}

/** 切换到历史会话。 */
function open(id: string): void {
  if (!busy.value) currentId.value = id;
}

/** 删除一个历史会话（只删聊天记录，与文件无关）。 */
function remove(id: string): void {
  if (busy.value && id === currentId.value) return;
  sessions.value = sessions.value.filter((s) => s.id !== id);
  if (currentId.value === id) currentId.value = sessions.value[0]?.id ?? "";
}

export const agent = {
  sessions,
  currentId,
  messages,
  streaming,
  busy,
  error,
  ask,
  cancel,
  clear,
  open,
  remove,
  addToBasket,
  exportReport,
  hasKey,
  setKey,
  clearKey,
};
