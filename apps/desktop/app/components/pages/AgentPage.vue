<!-- AI 助手：分析扫描结果，给出预删除方案（原因、类别），只能把内容放入删除篮。 -->
<script setup lang="ts">
import { computed, ref } from "vue";

import { fmtSize } from "@/lib/format";
import { t } from "@/lib/i18n";
import { RpcError } from "@/protocol/rpc";
import { openSettingsTab } from "@/state/actions";
import { agent } from "@/state/agent";
import { activeTab, toast, useApp } from "@/state/store";

const tab = useApp((s) => activeTab(s));
const input = ref("");
const scanId = computed(() => tab.value?.scanId);
const exportFormat = ref("html");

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
  if (!text) return;
  input.value = "";
  void agent.ask(text, scanId.value);
}

/** 置信度对应的样式类。 */
function tone(confidence: string): string {
  return confidence === "高" ? "high" : confidence === "中" ? "mid" : "low";
}
</script>

<template>
  <div class="agent-page">
    <header class="agent-head">
      <div>
        <h1>{{ t("AI 助手") }}</h1>
        <p class="notice">
          {{ t("AI 只能查询扫描结果并把内容放入删除篮，不能执行删除；最终删除请你在删除篮中自行确认。") }}
          <button class="link" @click="openSettingsTab('agent')">{{ t("设置 API") }}</button>
        </p>
      </div>
      <button class="ghost" :disabled="!agent.messages.value.length" @click="agent.clear()">{{ t("清空会话") }}</button>
    </header>

    <div class="chat">
      <div v-for="(m, i) in agent.messages.value" :key="i" :class="['msg', m.role]">
        <span class="who">{{ m.role === "user" ? t("你") : t("助手") }}</span>
        <div class="text">{{ m.text }}</div>
      </div>
      <div v-if="agent.streaming.value" class="msg assistant">
        <span class="who">{{ t("助手") }}</span>
        <div class="text">{{ agent.streaming.value }}</div>
      </div>
      <div v-if="agent.error.value" class="error">{{ agent.error.value }}</div>
    </div>

    <section v-if="agent.grouped.value.length" class="proposals">
      <div class="proposals-head">
        <h2>{{ t("预删除方案") }}</h2>
        <div class="export">
          <select v-model="exportFormat" :aria-label="t('导出格式')">
            <option value="html">HTML</option>
            <option value="csv">CSV</option>
            <option value="json">JSON</option>
          </select>
          <button class="ghost" @click="exportProposals()">{{ t("导出提案") }}</button>
        </div>
      </div>
      <div v-for="group in agent.grouped.value" :key="group.name" class="group">
        <h3>{{ group.name }} <span class="count">{{ group.items.length }}</span></h3>
        <article v-for="p in group.items" :key="p.path" class="item">
          <div class="row">
            <code :title="p.path">{{ p.path }}</code>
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

    <footer class="composer">
      <div class="summary">
        {{ t("已暂存 {n} 项 · 可释放 {size}", { n: String(agent.staged.value), size: fmtSize(agent.freeable.value, true) }) }}
      </div>
      <textarea
        v-model="input"
        rows="3"
        :placeholder="t('例如：这块盘上哪些缓存可以清理？为什么？')"
        @keydown.enter.exact.prevent="send"
      />
      <div class="actions">
        <button class="primary" :disabled="agent.busy.value || !input.trim()" @click="send">
          {{ agent.busy.value ? t("分析中…") : t("发送") }}
        </button>
        <button class="ghost" :disabled="!agent.busy.value" @click="agent.cancel()">{{ t("取消") }}</button>
      </div>
    </footer>
  </div>
</template>

<style scoped>
.agent-page { display: flex; flex-direction: column; height: 100%; gap: 12px; padding: 16px 20px; overflow: auto; }
.agent-head { display: flex; justify-content: space-between; align-items: flex-start; gap: 16px; }
.agent-head h1 { font-size: 20px; margin: 0 0 6px; }
.notice { color: var(--text-muted, #888); font-size: 13px; margin: 0; }
.link { background: none; border: none; color: var(--accent, #6c8cff); cursor: pointer; padding: 0 4px; }
.chat { display: flex; flex-direction: column; gap: 10px; min-height: 160px; }
.msg { display: flex; gap: 8px; font-size: 14px; }
.msg .who { flex: 0 0 40px; color: var(--text-muted, #888); }
.msg .text { white-space: pre-wrap; word-break: break-word; }
.msg.user .text { background: var(--surface, rgba(128,128,128,.12)); border-radius: 6px; padding: 6px 10px; }
.error { color: #e06c75; font-size: 13px; }
.proposals-head { display: flex; justify-content: space-between; align-items: center; gap: 12px; }
.proposals h2 { font-size: 16px; margin: 0; }
.export { display: flex; gap: 6px; align-items: center; }
.group h3 { font-size: 14px; margin: 8px 0 4px; }
.count { color: var(--text-muted, #888); font-weight: normal; }
.item { border: 1px solid var(--border, rgba(128,128,128,.25)); border-radius: 6px; padding: 8px 10px; margin-bottom: 6px; }
.row { display: flex; align-items: center; gap: 10px; }
.row code { flex: 1; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 12px; }
.size { font-variant-numeric: tabular-nums; }
.tone { font-size: 12px; padding: 1px 6px; border-radius: 4px; }
.tone.high { background: rgba(63,185,80,.18); }
.tone.mid { background: rgba(210,153,34,.18); }
.tone.low { background: rgba(128,128,128,.18); }
.staged { font-size: 12px; color: #3fb950; }
.reason, .command, .refuse { font-size: 12px; color: var(--text-muted, #888); margin: 6px 0 0; }
.command code { color: var(--accent, #6c8cff); }
.refuse { color: #e06c75; }
.composer { position: sticky; bottom: 0; display: flex; flex-direction: column; gap: 6px; padding-top: 8px; }
.summary { font-size: 12px; color: var(--text-muted, #888); }
textarea { width: 100%; box-sizing: border-box; resize: vertical; }
.actions { display: flex; gap: 8px; }
.primary, .ghost { padding: 6px 14px; cursor: pointer; }
.primary:disabled, .ghost:disabled { opacity: .5; cursor: default; }
</style>
