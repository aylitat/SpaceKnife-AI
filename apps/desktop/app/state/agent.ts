// AI 助手的会话状态与请求（docs/agent-plan.md §6）。协议生成物尚未重生成，这里用本地类型，
// 通过显式转换调用 agent.ask / agent.chunk，等生成物更新后可换成 Methods 类型。

import { computed, ref } from "vue";

import { client } from "@/state/actions";

/** 一条预删除提案（与 sk-protocol/src/agent.rs 的 ProposalItem 对应）。 */
export interface AgentProposal {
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

/** 一条对话消息。 */
export interface AgentMessage {
  role: "user" | "assistant";
  text: string;
}

const messages = ref<AgentMessage[]>([]);
const proposals = ref<AgentProposal[]>([]);
const streaming = ref("");
const busy = ref(false);
const staged = ref(0);
const freeable = ref(0);
const error = ref("");

/** 按类别分组的提案，用于界面分组展示。 */
const grouped = computed(() => {
  const map = new Map<string, AgentProposal[]>();
  for (const p of proposals.value) {
    const key = p.class_name || p.class_id || "其他";
    const list = map.get(key) ?? [];
    list.push(p);
    map.set(key, list);
  }
  return [...map.entries()].map(([name, items]) => ({ name, items }));
});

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

/** 发起一次提问；流式文本通过 agent.chunk 更新。 */
async function ask(text: string, scanId?: string, node?: number): Promise<void> {
  if (busy.value || !text.trim()) return;
  busy.value = true;
  error.value = "";
  streaming.value = "";
  messages.value.push({ role: "user", text });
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
    })) as AgentAnswer;
    messages.value.push({ role: "assistant", text: result.text });
    proposals.value = result.proposals ?? [];
    staged.value = result.staged ?? 0;
    freeable.value = result.freeable ?? 0;
  } catch (err) {
    error.value = String(err);
    messages.value.push({ role: "assistant", text: "" });
  } finally {
    streaming.value = "";
    off();
    busy.value = false;
  }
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

/** 把当前提案导出成 CSV / JSON / HTML 文件（返回写入字节数）。 */
async function exportReport(format: string, path: string): Promise<number> {
  const call = rpc<(m: string, p: unknown) => Promise<{ bytes: number }>>("call");
  const r = await call("agent.export", {
    proposals: proposals.value,
    format,
    path,
  });
  return r.bytes;
}

/** 取消正在进行的提问。 */
function cancel(): void {
  if (!busy.value) return;
  const notify = rpc<(m: string, p: unknown) => void>("notify");
  notify("agent.cancel", { request_id: `agent-${sequence}` });
}

/** 清空当前会话。 */
function clear(): void {
  messages.value = [];
  proposals.value = [];
  staged.value = 0;
  freeable.value = 0;
  error.value = "";
}

export const agent = {
  messages,
  proposals,
  streaming,
  grouped,
  busy,
  staged,
  freeable,
  error,
  ask,
  cancel,
  clear,
  exportReport,
  hasKey,
  setKey,
  clearKey,
};
