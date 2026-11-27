<!-- AI 助手：分析扫描结果，给出预删除方案（原因、类别），只能把内容放入删除篮。 -->
<script setup lang="ts">
import { computed, ref } from "vue";

import { fmtSize } from "@/lib/format";
import { t } from "@/lib/i18n";
import { RpcError } from "@/protocol/rpc";
import { openSettingsTab } from "@/state/actions";
import { agent } from "@/state/agent";
import { activeTab, toast, useApp } from "@/state/store";

// 侧栏使用时由扫描页传入 scanId；独立标签页时回退到当前活动标签。
const props = defineProps<{ scanId?: string }>();
const tab = useApp((s) => activeTab(s));
const input = ref("");
const scanId = computed(() => props.scanId ?? tab.value?.scanId);
const exportFormat = ref("html");
const inSidebar = computed(() => props.scanId !== undefined);

/** 示例问法，点击直接填入并发送。 */
const examples = computed(() => [
  t("这块盘上哪些缓存可以清理？为什么？"),
  t("找出所有大于 1GB 的视频文件"),
  t("把某个文件夹加入删除篮"),
  t("删除篮里有什么？"),
  t("对比两个快照，哪些文件夹增长最多？"),
]);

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
  <div :class="['agent-page', { sidebar: inSidebar }]">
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

    <details class="guide" open>
      <summary>{{ t("使用说明") }}</summary>
      <ol class="guide-steps">
        <li>{{ t("先到「设置 › AI 助手」填 API 地址、密钥和模型并启用，密钥只存本机私有文件。") }}</li>
        <li>{{ t("打开或扫描一份数据后，助手基于当前这份扫描回答；没有打开数据时请先扫描或打开快照。") }}</li>
        <li>{{ t("直接提问：助手给出方案与理由，可让它把建议项放入删除篮。") }}</li>
        <li>{{ t("删除篮里只有「被主动放入」的项：打开快照本身不会自动往里加东西，所以问「删除篮里有什么」为空是正常的。要让内容入篮，请明确让它把某个文件或文件夹加入删除篮。") }}</li>
        <li>{{ t("助手没有删除权限，不能执行删除或清空；最终删除请到删除篮里自行确认。") }}</li>
      </ol>
      <div class="guide-examples">
        <span class="guide-label">{{ t("试着这样问") }}</span>
        <button v-for="e in examples" :key="e" class="ghost tiny" @click="askExample(e)">{{ e }}</button>
      </div>
    </details>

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
.agent-page.sidebar { padding: 10px 12px; gap: 10px; }
.agent-page.sidebar .agent-head h1 { font-size: 15px; }
.agent-head { display: flex; justify-content: space-between; align-items: flex-start; gap: 16px; }
.agent-head h1 { font-size: 18px; margin: 0 0 6px; color: var(--sk-color-text-primary); }
.notice { color: var(--sk-color-text-secondary); font-size: var(--sk-font-size-small); margin: 0; }
.guide {
  border-radius: var(--sk-radius-md); padding: 8px 12px;
  background: var(--sk-color-bg-panel); box-shadow: inset 0 0 0 1px var(--sk-color-line-subtle);
}
.guide > summary {
  cursor: pointer; color: var(--sk-color-text-primary); font-size: var(--sk-font-size-small);
  font-weight: var(--sk-font-weight-medium);
}
.guide-steps {
  margin: 8px 0 0; padding-left: 20px; color: var(--sk-color-text-secondary);
  font-size: var(--sk-font-size-small); line-height: 1.6;
}
.guide-steps li + li { margin-top: 3px; }
.guide-examples { display: flex; flex-wrap: wrap; align-items: center; gap: 6px; margin-top: 10px; }
.guide-label { color: var(--sk-color-text-tertiary); font-size: var(--sk-font-size-small); }
.chat { display: flex; flex-direction: column; gap: 10px; min-height: 160px; }
.msg { display: flex; gap: 8px; font-size: var(--sk-font-size-body); }
.msg .who { flex: 0 0 40px; color: var(--sk-color-text-tertiary); }
.msg .text { white-space: pre-wrap; word-break: break-word; color: var(--sk-color-text-primary); }
.msg.user .text {
  background: var(--sk-color-bg-field); border-radius: var(--sk-radius-md); padding: 6px 10px;
  box-shadow: inset 0 0 0 1px var(--sk-color-line-subtle);
}
.error { color: var(--sk-color-status-danger); font-size: var(--sk-font-size-small); }
.proposals-head { display: flex; justify-content: space-between; align-items: center; gap: 12px; }
.proposals h2 { font-size: 15px; margin: 0; color: var(--sk-color-text-primary); }
.export { display: flex; gap: 6px; align-items: center; }
.export select {
  height: var(--sk-control-height-md); padding: 0 8px; border: 0; border-radius: var(--sk-radius-md);
  outline: none; background: var(--sk-color-bg-field); box-shadow: inset 0 0 0 1px var(--sk-color-line-strong);
  color: var(--sk-color-text-primary); font-size: var(--sk-font-size-small);
}
.group h3 { font-size: 13px; margin: 10px 0 4px; color: var(--sk-color-text-secondary); }
.count { color: var(--sk-color-text-tertiary); font-weight: normal; }
.item {
  border-radius: var(--sk-radius-md); padding: 8px 10px; margin-bottom: 6px;
  background: var(--sk-color-bg-panel); box-shadow: inset 0 0 0 1px var(--sk-color-line-subtle);
}
.row { display: flex; align-items: center; gap: 10px; }
.row code { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-family: var(--sk-font-family-mono); font-size: var(--sk-font-size-small); color: var(--sk-color-text-primary); }
.size { font-variant-numeric: tabular-nums; color: var(--sk-color-text-secondary); }
.tone {
  font-size: var(--sk-font-size-small); padding: 1px 7px; border-radius: var(--sk-radius-sm);
  color: var(--sk-color-text-secondary);
}
.tone.high { background: color-mix(in srgb, var(--sk-color-status-success) 16%, transparent); color: var(--sk-color-status-success); }
.tone.mid { background: color-mix(in srgb, var(--sk-color-status-warning) 16%, transparent); color: var(--sk-color-status-warning); }
.tone.low { background: var(--sk-color-bg-active); color: var(--sk-color-text-tertiary); }
.staged { font-size: var(--sk-font-size-small); color: var(--sk-color-status-success); }
.reason, .command, .refuse { font-size: var(--sk-font-size-small); color: var(--sk-color-text-secondary); margin: 6px 0 0; }
.command code { font-family: var(--sk-font-family-mono); color: var(--sk-color-accent-default); }
.refuse { color: var(--sk-color-status-danger); }
.composer {
  position: sticky; bottom: 0; display: flex; flex-direction: column; gap: 8px; padding: 8px 0 4px;
  background: var(--sk-color-bg-window);
}
.summary { font-size: var(--sk-font-size-small); color: var(--sk-color-text-secondary); }
.composer textarea {
  width: 100%; box-sizing: border-box; resize: vertical; padding: 8px 10px; border: 0;
  border-radius: var(--sk-radius-md); outline: none; background: var(--sk-color-bg-field);
  box-shadow: inset 0 0 0 1px var(--sk-color-line-strong); color: var(--sk-color-text-primary);
  font: inherit; user-select: text;
}
.composer textarea:focus { box-shadow: inset 0 0 0 1px var(--sk-color-accent-default); }
.composer textarea::placeholder { color: var(--sk-color-text-tertiary); }
.actions { display: flex; gap: 8px; }
</style>
