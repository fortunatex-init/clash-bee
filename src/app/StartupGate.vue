<script setup lang="ts">
import { computed, onMounted, ref } from 'vue'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { ShieldCheck } from '@lucide/vue'
import App from '../App.vue'

// 在挂载 App 之前确认，避免订阅、代理和更新任务提前启动。浏览器开发桥没有桌面生命周期。
const native = isTauri()
const accepted = ref(!native)
const loading = ref(native)
const checked = ref(false)
const saving = ref(false)
const error = ref(false)
const english = ref(!navigator.language.toLowerCase().startsWith('zh'))
const text = computed(() => english.value ? {
  title: 'Terms of use and disclaimer',
  restriction: 'Check the rules where you use this software',
  law: 'Local laws may restrict or prohibit proxy tools or cross-border network access. Do not use Clash Bee where prohibited or without required authorization. If unsure, stop and check before continuing.',
  scope: 'Authorized use only',
  use: 'Use only networks and services you are authorized to access. Do not use this software for unauthorized access, unlawful interception or other illegal activity.',
  safety: 'Connections and data',
  data: 'Clash Bee does not provide proxy services. Routing through a third party may expose traffic to that provider. Use trusted configurations. Connection history and logs are stored locally. Clash Bee checks GitHub for updates at startup by default. You can turn this off in Settings → Preferences → Client updates.',
  limit: 'Limits of liability',
  risk: 'Connections may fail. Anonymity and uninterrupted service are not guaranteed. To the extent allowed by law, the software is provided as is. Nothing here limits mandatory consumer rights or excludes liability that cannot lawfully be excluded.',
  confirm: 'I have read and understood this notice and will comply with applicable law.',
  leave: 'Exit', enter: 'Continue', failure: 'Cannot read or save your choice. Check local permissions and retry.',
} : {
  title: '使用须知与免责声明',
  restriction: '请先确认所在地的使用规定',
  law: '部分国家或地区限制或禁止使用代理工具或进行跨境网络访问。当地法律禁止使用，或您尚未取得必要许可时，请勿使用 Clash Bee。如不确定，请先退出并核实。',
  scope: '仅限合法、授权的用途',
  use: '请仅访问您有权使用的网络和服务。不得使用本软件进行未授权访问、非法截取通信或其他违法活动。',
  safety: '网络与数据风险',
  data: 'Clash Bee 不提供代理服务。第三方节点可能接触经其转发的流量，请使用可信配置。连接历史和日志保存在本机。默认在启动时检查更新，可在「应用设置 → 应用偏好 → 客户端更新」中关闭自动检查。',
  limit: '责任范围',
  risk: '网络连接可能中断，本软件不保证匿名性或服务连续性。在法律允许的范围内，软件按现状提供。本声明不限制法定消费者权利，也不排除或减轻依法不得免除的责任。',
  confirm: '我已阅读并理解以上内容，承诺遵守适用法律法规。',
  leave: '退出', enter: '确认并继续', failure: '无法读取或保存确认记录，请检查本机权限后重试。',
})

/** 查询只读状态，用户主动确认且本机保存成功后才进入主界面。 */
async function notice(accept: boolean) {
  if (saving.value || (accept && !checked.value)) return
  saving.value = true
  error.value = false
  try {
    accepted.value = await invoke<boolean>('desktop_notice', { accept })
    error.value = accept && !accepted.value
  } catch {
    error.value = true
  } finally {
    loading.value = false
    saving.value = false
  }
}

/** 未确认时关闭窗口会直接退出，不会隐藏到托盘。 */
async function exit() {
  await getCurrentWindow().close()
}

onMounted(() => {
  if (native) void notice(false)
})
</script>

<template>
  <App v-if="accepted" />
  <main v-else class="welcome" :lang="english ? 'en' : 'zh-CN'" data-tauri-drag-region>
    <section v-if="!loading" aria-labelledby="usage-title">
      <header data-tauri-drag-region="deep">
        <img src="/bee.svg" width="32" height="32" alt="" />
        <b>Clash Bee</b>
        <button type="button" @click="english = !english">{{ english ? '简体中文' : 'English' }}</button>
      </header>
      <article tabindex="0">
        <h1 id="usage-title"><ShieldCheck :size="24" />{{ text.title }}</h1>
        <div class="restriction">
          <h2>{{ text.restriction }}</h2>
          <p>{{ text.law }}</p>
        </div>
        <h2>{{ text.scope }}</h2>
        <p>{{ text.use }}</p>
        <h2>{{ text.safety }}</h2>
        <p>{{ text.data }}</p>
        <h2>{{ text.limit }}</h2>
        <p>{{ text.risk }}</p>
      </article>
      <footer>
        <label><input v-model="checked" type="checkbox" :disabled="saving" />{{ text.confirm }}</label>
        <p v-if="error" role="alert">{{ text.failure }}</p>
        <div class="choices">
          <button type="button" :disabled="saving" @click="exit">{{ text.leave }}</button>
          <button class="continue" type="button" :disabled="!checked || saving" @click="notice(true)">
            {{ text.enter }}
          </button>
        </div>
      </footer>
    </section>
  </main>
</template>

<style scoped>
.welcome {
  display: grid;
  place-items: center;
  height: 100dvh;
  background: #f1f5fb;
  color: #111f39;
  padding: clamp(10px, 3vh, 30px);
  --brand: #235bff;
}
section {
  width: min(660px, 100%);
  max-height: 100%;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  border-radius: 20px;
  background: white;
  box-shadow: 0 12px 45px #14397718;
}
header, h1, label, .choices { display: flex; align-items: center; gap: 10px; }
header {
  padding: 18px 28px;
  color: white;
  background: #102b58;
  font-size: 19px;
  font-weight: 700;
}
header button { margin-left: auto; font-size: 13px; font-weight: 500; }
article { overflow: auto; padding: 20px 28px; }
h1 { font-size: 21px; font-weight: 700; }
svg { color: var(--brand); }
h2 { font-size: 14px; font-weight: 650; margin: 14px 0 4px; }
p { font-size: 13px; line-height: 1.65; color: #475b78; }
.restriction { margin-top: 16px; padding: 13px 15px; background: #eef4ff; border-radius: 12px; }
.restriction h2 { color: #1648bf; margin-top: 0; }
.restriction p { color: #193969; }
footer { padding: 16px 28px 20px; border-top: 1px solid #e4e9f2; font-size: 13px; }
label { cursor: pointer; }
input { accent-color: var(--brand); width: 16px; height: 16px; flex-shrink: 0; }
.choices { margin-top: 16px; justify-content: flex-end; }
.choices button { padding: 9px 22px; border-radius: 9px; border: 1px solid #dce5f4; }
.choices .continue { color: white; background: var(--brand); border-color: var(--brand); }
.continue:disabled { opacity: 0.48; cursor: not-allowed; }
[role="alert"] { color: #bd2940; }
</style>
