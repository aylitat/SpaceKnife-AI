<!-- AI 助手：分析扫描结果，给出预删除方案（原因、类别），只能把内容放入删除篮，不能执行删除。
     侧栏模式下复用 .inspector 外壳（与详情面板同宽、可拖拽），独立标签页模式下铺满内容区。 -->
<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";

import Icon from "@/components/ui/Icon.vue";
import { fmtSize } from "@/lib/format";
import { t } from "@/lib/i18n";
import { RpcError } from "@/protocol/rpc";
import { openSettingsTab } from "@/state/actions";
import { agent } from "@/state/agent";
import { activeTab, set, toast, useApp } from "@/state/store";

// 侧栏使用时由扫描页传入 scanId；独立标签页时回退到当前活动标签。
const props = defineProps<{ scanId?: string }>();
const tab = useApp((s) => activeTab(s));
const input = ref("");
const scanId = computed(() => props.scanId ?? tab.value?.scanId);
const exportFormat = ref("html");
const inSidebar = computed(() => props.scanId !== undefined);
const body = ref<HTMLElement | null>(null);
const showGuide = ref(false);

/** 示例问法，点击直接填入并发送。 */
const examples = computed(() => [
  t("这块盘上哪些缓存可以清理？为什么？"),
  t("找出所有大于 1GB 的视频文件"),
  t("把某个文件夹加入删除篮"),
  t("删除篮里有什么？"),
]);

/** 会话为空时展示欢迎区（说明 + 示例）。 */
const empty = computed(() => !agent.messages.value.length && !agent.streaming.value && !agent.busy.value);

/** 新消息或流式文本变化时滚到底部。 */
function scrollToEnd(): void {
  void nextTick(() => {
    const el = body.value;
    if (el) el.scrollTop = el.scrollHeight;
  });
}
watch(() => [agent.messages.value.length, agent.streaming.value, agent.proposals.value.length], scrollToEnd);

/** 用示例问法提问。 */
function askExample(text: string): void {
  input.value = text;
  send();
}

/** 把当前提案导出到用户选定的文件。 */
async function exportProposals(): Promise<void> {
  if (!agent.proposals.value.length) return;
  const ext = exportFormat.value;
  const path = await window.sk.dialog.saveFile({
    title: t("导出清理提案"),
    defaultName: `SpaceKnife-提案.${ext}`,
    filters: [{ name: ext.toUpperCase(), extensions: [ext] }],
  });
  if (!path) return;
  try {
    const bytes = await agent.exportReport(ext, path);
    toast(t("已导出 {size}", { size: fmtSize(bytes, true) }));
    window.sk.shell.showItemInFolder(path);
  } catch (err) {
    toast(err instanceof RpcError ? err.message : String(err));
  }
}

/** 发送问题，带上当前扫描作为上下文。 */
function send(): void {
  const text = input.value.trim();
  if (!text || agent.busy.value) return;
  input.value = "";
  void agent.ask(text, scanId.value);
}

/** Enter 发送，Shift+Enter 换行；输入法组字中不发送。 */
function onKey(e: KeyboardEvent): void {
  if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
  e.preventDefault();
  send();
}

/** 置信度对应的样式类。 */
function tone(confidence: string): string {
  return confidence === "高" ? "high" : confidence === "中" ? "mid" : "low";
}
</script>

<template>
  <aside :class="inSidebar ? 'inspector agent-side' : 'agent-page'" :aria-label="t('AI 助手')">
    <div class="inspector-head">
      <span class="agent-title"><Icon name="command" :size="14" />{{ t("AI 助手") }}</span>
      <div class="inspector-tools">
        <button class="icon-btn small" :aria-label="t('使用说明')" :title="t('使用说明')" :aria-pressed="showGuide" @click="showGuide = !showGuide">
          <Icon name="info" />
        </button>
        <button class="icon-btn small" :aria-label="t('设置 API')" :title="t('设置 API')" @click="openSettingsTab('agent')">
          <Icon name="settings" />
        </button>
        <button class="icon-btn small" :aria-label="t('清空会话')" :title="t('清空会话')" :disabled="!agent.messages.value.length" @click="agent.clear()">
          <Icon name="refresh" />
        </button>
        <button v-if="inSidebar" class="icon-btn small" :aria-label="t('关闭 AI 助手')" :title="t('关闭 AI 助手')" @click="set({ agentOpen: false })">
          <Icon name="sidebar" />
        </button>
      </div>
    </div>

    <div ref="body" class="agent-body">
      <p class="notice">{{ t("AI 只能查询、标记和把内容放入删除篮，不能执行删除；最终删除请你在删除篮中自行确认。") }}</p>

      <section v-if="showGuide || empty" class="guide">
        <ol class="guide-steps">
          <li>{{ t("先到「设置 › AI 助手」填 API 地址、密钥和模型并启用。") }}</li>
          <li>{{ t("助手基于当前打开的扫描或快照回答。") }}</li>
          <li>{{ t("让它列清单、给理由，或把指定文件/文件夹加入删除篮。") }}</li>
          <li>{{ t("删除篮只含被主动放入的项；真实删除只能由你在删除篮里手动执行。") }}</li>
        </ol>
        <div class="guide-examples">
          <button v-for="e in examples" :key="e" class="chip" :disabled="agent.busy.value" @click="askExample(e)">{{ e }}</button>
        </div>
      </section>

      <div v-for="(m, i) in agent.messages.value" :key="i" :class="['bubble', m.role]">
        <div v-if="m.text" class="text">{{ m.text }}</div>
      </div>
      <div v-if="agent.busy.value" class="bubble assistant">
        <div class="text">{{ agent.streaming.value || t("分析中…") }}</div>
      </div>
      <div v-if="agent.error.value" class="error">{{ agent.error.value }}</div>

      <section v-if="agent.grouped.value.length" class="proposals">
        <div class="proposals-head">
          <h2>{{ t("预删除方案") }}</h2>
          <div class="export">
            <select v-model="exportFormat" :aria-label="t('导出格式')">
              <option value="html">HTML</option>
              <option value="csv">CSV</option>
              <option value="json">JSON</option>
            </select>
            <button class="ghost tiny" @click="exportProposals()">{{ t("导出") }}</button>
          </div>
        </div>
        <div v-for="group in agent.grouped.value" :key="group.name" class="group">
          <h3>{{ group.name }} <span class="count">{{ group.items.length }}</span></h3>
          <article v-for="p in group.items" :key="p.path" class="item">
            <code :title="p.path">{{ p.path }}</code>
            <div class="meta">
              <span class="size">{{ fmtSize(p.alloc, true) }}</span>
              <span :class="['tone', tone(p.confidence)]">{{ p.confidence }}</span>
              <span v-if="p.staged" class="staged">{{ t("已入篮") }}</span>
            </div>
            <p v-if="p.reason || p.note" class="reason">{{ p.reason || p.note }}</p>
            <p v-if="p.command" class="command"><code>{{ p.command }}</code> · {{ t("仅展示，不会执行") }}</p>
            <p v-if="p.refuse_reason" class="refuse">{{ p.refuse_reason }}</p>
          </article>
        </div>
      </section>
    </div>

    <footer class="composer">
      <div v-if="agent.staged.value" class="summary">
        {{ t("已暂存 {n} 项 · 可释放 {size}", { n: String(agent.staged.value), size: fmtSize(agent.freeable.value, true) }) }}
        <button class="link" @click="set({ basketOpen: true, agentOpen: false })">{{ t("打开删除篮") }}</button>
      </div>
      <div class="input-box">
        <textarea
          v-model="input"
          rows="2"
          :placeholder="scanId ? t('输入问题，Enter 发送，Shift+Enter 换行') : t('请先打开扫描或快照')"
          :disabled="!scanId"
          @keydown="onKey"
        />
        <button v-if="agent.busy.value" class="icon-btn small" :aria-label="t('取消')" :title="t('取消')" @click="agent.cancel()">
          <Icon name="close" />
        </button>
        <button v-else class="primary small" :disabled="!input.trim() || !scanId" @click="send">{{ t("发送") }}</button>
      </div>
    </footer>
  </aside>
</template>

<style scoped>
.agent-page { display: flex; flex-direction: column; height: 100%; min-height: 0; flex: 1 1 auto; }
.agent-title { display: flex; align-items: center; gap: 6px; font-weight: 600; font-size: 13px; color: var(--sk-color-text-primary); }
.agent-body {
  flex: 1 1 auto; min-height: 0; overflow: auto; padding: 12px; display: flex; flex-direction: column; gap: 10px;
  user-select: text;
}
.notice { margin: 0; color: var(--sk-color-text-tertiary); font-size: var(--sk-font-size-small); line-height: 1.5; }
.guide {
  border-radius: var(--sk-radius-md); padding: 8px 10px; background: var(--sk-color-bg-raised);
  box-shadow: inset 0 0 0 1px var(--sk-color-line-subtle);
}
.guide-steps { margin: 0; padding-left: 18px; color: var(--sk-color-text-secondary); font-size: var(--sk-font-size-small); line-height: 1.6; }
.guide-examples { display: flex; flex-direction: column; gap: 4px; margin-top: 8px; }
.chip {
  text-align: left; padding: 5px 8px; border: 0; border-radius: var(--sk-radius-md); background: var(--sk-color-bg-field);
  box-shadow: inset 0 0 0 1px var(--sk-color-line-subtle); color: var(--sk-color-text-primary); font-size: var(--sk-font-size-small);
}
.chip:hover:not(:disabled) { background: var(--sk-color-bg-hover); }
.bubble { display: flex; }
.bubble.user { justify-content: flex-end; }
.bubble .text {
  max-width: 88%; white-space: pre-wrap; word-break: break-word; padding: 7px 10px; border-radius: var(--sk-radius-lg);
  font-size: var(--sk-font-size-body); line-height: 1.55; color: var(--sk-color-text-primary);
}
.bubble.user .text { background: color-mix(in srgb, var(--sk-color-accent-default) 18%, transparent); }
.bubble.assistant .text { background: var(--sk-color-bg-raised); box-shadow: inset 0 0 0 1px var(--sk-color-line-subtle); }
.error { color: var(--sk-color-status-danger); font-size: var(--sk-font-size-small); word-break: break-word; }
.proposals-head { display: flex; justify-content: space-between; align-items: center; gap: 8px; }
.proposals h2 { font-size: 13px; margin: 4px 0 0; color: var(--sk-color-text-primary); }
.export { display: flex; gap: 4px; align-items: center; }
.export select {
  height: 24px; padding: 0 6px; border: 0; border-radius: var(--sk-radius-md); outline: none; background: var(--sk-color-bg-field);
  box-shadow: inset 0 0 0 1px var(--sk-color-line-strong); color: var(--sk-color-text-primary); font-size: var(--sk-font-size-small);
}
.group h3 { font-size: 12px; margin: 8px 0 4px; color: var(--sk-color-text-secondary); }
.count { color: var(--sk-color-text-tertiary); font-weight: normal; }
.item {
  border-radius: var(--sk-radius-md); padding: 6px 8px; margin-bottom: 4px; background: var(--sk-color-bg-raised);
  box-shadow: inset 0 0 0 1px var(--sk-color-line-subtle);
}
.item > code {
  display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; direction: rtl; text-align: left;
  font-family: var(--sk-font-family-mono); font-size: var(--sk-font-size-small); color: var(--sk-color-text-primary);
}
.meta { display: flex; align-items: center; gap: 8px; margin-top: 3px; font-size: var(--sk-font-size-small); }
.size { font-variant-numeric: tabular-nums; color: var(--sk-color-text-secondary); }
.tone { padding: 0 6px; border-radius: var(--sk-radius-sm); color: var(--sk-color-text-secondary); }
.tone.high { background: color-mix(in srgb, var(--sk-color-status-success) 16%, transparent); color: var(--sk-color-status-success); }
.tone.mid { background: color-mix(in srgb, var(--sk-color-status-warning) 16%, transparent); color: var(--sk-color-status-warning); }
.tone.low { background: var(--sk-color-bg-active); color: var(--sk-color-text-tertiary); }
.staged { color: var(--sk-color-status-success); }
.reason, .command, .refuse { font-size: var(--sk-font-size-small); color: var(--sk-color-text-secondary); margin: 4px 0 0; }
.command code { font-family: var(--sk-font-family-mono); color: var(--sk-color-accent-default); }
.refuse { color: var(--sk-color-status-danger); }
.composer { flex: none; display: flex; flex-direction: column; gap: 6px; padding: 8px; border-top: 1px solid var(--sk-color-line-subtle); }
.summary { display: flex; justify-content: space-between; gap: 8px; font-size: var(--sk-font-size-small); color: var(--sk-color-text-secondary); }
.input-box {
  display: flex; align-items: flex-end; gap: 6px; padding: 6px; border-radius: var(--sk-radius-md); background: var(--sk-color-bg-field);
  box-shadow: inset 0 0 0 1px var(--sk-color-line-strong);
}
.input-box:focus-within { box-shadow: inset 0 0 0 1px var(--sk-color-accent-default); }
.input-box textarea {
  flex: 1 1 auto; min-width: 0; max-height: 160px; resize: none; border: 0; outline: none; background: transparent;
  color: var(--sk-color-text-primary); font: inherit; user-select: text;
}
.input-box textarea::placeholder { color: var(--sk-color-text-tertiary); }
</style>
