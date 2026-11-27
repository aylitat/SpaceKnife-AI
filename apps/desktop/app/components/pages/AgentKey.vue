<!-- 「AI 助手」: LLM API key, stored in a private backend file (never in settings.json). -->
<script setup lang="ts">
import { onMounted, ref } from "vue";

import SetRow from "@/components/pages/SetRow.vue";
import { t } from "@/lib/i18n";
import { agent } from "@/state/agent";
import { toast } from "@/state/store";

const configured = ref(false);
const key = ref("");
const busy = ref(false);

/** 读取是否已配置（不取回密钥明文）。 */
async function refresh(): Promise<void> {
  try {
    configured.value = await agent.hasKey();
  } catch {
    configured.value = false;
  }
}

/** 保存密钥；成功后清空输入框。 */
async function save(): Promise<void> {
  if (!key.value.trim() || busy.value) return;
  busy.value = true;
  try {
    await agent.setKey(key.value.trim());
    key.value = "";
    configured.value = true;
    toast(t("API 密钥已保存"));
  } catch (err) {
    toast(String(err));
  } finally {
    busy.value = false;
  }
}

/** 清除密钥。 */
async function clear(): Promise<void> {
  if (busy.value) return;
  busy.value = true;
  try {
    await agent.clearKey();
    configured.value = false;
    toast(t("API 密钥已清除"));
  } catch (err) {
    toast(String(err));
  } finally {
    busy.value = false;
  }
}

onMounted(refresh);
</script>

<template>
  <section class="set-group" :aria-label="t('API 密钥')">
    <div class="set-group-head">
      <h2>{{ t("API 密钥") }}</h2>
    </div>
    <div class="set-card">
      <SetRow
        :name="t('API 密钥')"
        :desc="configured ? t('已配置密钥，可直接用 AI 助手提问；重新输入会覆盖。') : t('填入你自己的模型 API 密钥，保存在本机私有文件中，不会写入设置文件、也不会回传界面。')"
      >
        <div class="key-row">
          <input
            v-model="key"
            class="set-text-input"
            type="password"
            autocomplete="off"
            :placeholder="t('粘贴 API 密钥')"
            :aria-label="t('API 密钥')"
            @keydown.enter.prevent="save"
          />
          <button class="primary small" :disabled="busy || !key.trim()" @click="save">{{ t("保存密钥") }}</button>
          <button class="ghost small" :disabled="busy || !configured" @click="clear">{{ t("清除") }}</button>
        </div>
      </SetRow>
      <div class="key-status" :class="configured ? 'ok' : 'warn'">
        <span class="dot" />
        {{ configured ? t("已配置密钥") : t("尚未配置密钥，AI 助手无法使用") }}
      </div>
    </div>
  </section>
</template>

<style scoped>
.key-row { display: flex; align-items: center; gap: 8px; }
.key-row .set-text-input { width: 260px; }
.key-status {
  display: flex; align-items: center; gap: 7px;
  padding: 9px 16px; border-top: 1px solid var(--sk-color-line-subtle);
  font-size: var(--sk-font-size-small); color: var(--sk-color-text-secondary);
}
.key-status.ok { color: var(--sk-color-status-success); }
.key-status.warn { color: var(--sk-color-status-warning); }
.key-status .dot { flex: none; width: 7px; height: 7px; border-radius: 50%; background: currentColor; }
</style>
