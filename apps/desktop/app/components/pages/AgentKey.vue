<!-- 「AI 助手」: LLM API key, stored in a private backend file (never in settings.json). -->
<script setup lang="ts">
import { onMounted, ref } from "vue";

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
      <p class="muted">{{ t("填入你自己的模型 API 密钥，保存在本机私有文件中，不会写入设置文件、也不会回传界面。") }}</p>
      <p :class="['status', configured ? 'ok' : 'warn']">
        {{ configured ? t("已配置密钥") : t("尚未配置密钥，AI 助手无法使用") }}
      </p>
      <div class="key-row">
        <input
          v-model="key"
          type="password"
          autocomplete="off"
          :placeholder="t('粘贴 API 密钥')"
          :aria-label="t('API 密钥')"
          @keydown.enter.prevent="save"
        />
        <button class="primary" :disabled="busy || !key.trim()" @click="save">{{ t("保存密钥") }}</button>
        <button class="ghost" :disabled="busy || !configured" @click="clear">{{ t("清除") }}</button>
      </div>
    </div>
  </section>
</template>

<style scoped>
.set-card p { margin: 0 0 8px; }
.status { font-size: 13px; }
.status.ok { color: #3fb950; }
.status.warn { color: #d29922; }
.key-row { display: flex; gap: 8px; align-items: center; }
.key-row input { flex: 1; }
.primary, .ghost { padding: 6px 14px; cursor: pointer; }
.primary:disabled, .ghost:disabled { opacity: .5; cursor: default; }
</style>
