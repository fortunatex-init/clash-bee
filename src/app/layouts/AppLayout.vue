<script setup lang="ts">
import { t } from '@/lib/i18n'
import { computed } from 'vue'
import { updatePrompt, resetPrompt, beginUpdate, updating, progress, progressText, updateError, usesInstaller } from '@/features/maintenance/updates'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import CoreManager from '@/features/core/CoreManager.vue'
import { Check, Download, X, Moon, PanelLeftClose, PanelLeftOpen, Sun } from '@lucide/vue'
import { pages } from '@/app/router'
import { useNotice } from '@/composables/useNotice'
import { desktop } from '@/features/desktop/desktop'
import { version as clientVersion } from '../../../package.json'
import WindowControls from './WindowControls.vue'

const { notice } = useNotice()
const store = useSubscriptionStore()
const compact = computed(() => store.config.get('sidebarCollapsed'))
const dark = computed(() => store.config.get('dark'))
</script>

<template>
  <div class="shell" :class="{ dark, compact, desktop }">
    <aside id="main-sidebar" class="navpane">
      <button
        class="brand"
        :aria-label="t('Clash Bee 概览') + ' v' + clientVersion"
        :title="'Clash Bee v' + clientVersion"
        @click="$router.push('/')"
      >
        <img src="/bee.svg" width="37" height="37" alt="" />
        <span>Clash Bee<small>v{{ clientVersion }}</small></span>
      </button>
      <nav :aria-label="t('主导航')">
        <button
          v-for="page in pages"
          :key="page.name"
          :class="{ selected: $route.name === page.name }"
          :aria-label="t(page.meta.title)"
          :aria-current="$route.name === page.name ? 'page' : undefined"
          :title="t(page.meta.title)"
          @click="$router.push(page.path)"
        >
          <component
            :is="page.meta.icon"
            :size="19"
            :stroke-width="$route.name === page.name ? 2.15 : 1.75"
          />
          <span>{{ t(page.meta.title) }}</span>
        </button>
      </nav>
      <CoreManager />
    </aside>
    <main>
      <div class="workspace">
        <!-- Tauri 的 deep 拖动区域自动排除内部按钮，标题文字和留白均可拖动、双击。 -->
        <header class="topbar" :data-tauri-drag-region="desktop ? 'deep' : undefined">
          <div class="headline">
            <button
              class="iconbtn fold"
              aria-controls="main-sidebar"
              :aria-expanded="!compact"
              :aria-label="t(compact ? '展开侧栏' : '收起侧栏')"
              :title="t(compact ? '展开侧栏' : '收起侧栏')"
              @click="store.config.set('sidebarCollapsed', !compact)"
            >
              <component :is="compact ? PanelLeftOpen : PanelLeftClose" :size="22" aria-hidden="true" />
            </button>
            <h1>{{ t(String($route.meta.title ?? '')) }}</h1>
          </div>
          <div class="actions">
            <div id="page-actions" style="display: contents"></div>
            <span class="demo" v-if="store.busy" role="status"><span />{{ t('正在同步订阅') }}</span>
            <span v-if="!desktop || store.busy" class="hairline" />
            <button
              class="iconbtn"
              :title="t(dark ? '切换浅色模式' : '切换深色模式')"
              :aria-label="t(dark ? '切换浅色模式' : '切换深色模式')"
              @click="store.config.set('dark', !dark)"
            >
              <Sun v-if="dark" :size="19" /><Moon v-else :size="19" />
            </button>
            <template v-if="desktop">
              <span class="hairline" />
              <WindowControls />
            </template>
          </div>
        </header>
        <div :key="$route.path" class="view"><slot /></div>
      </div>
    </main>
    <aside v-if="updatePrompt" class="update-prompt" role="status">
      <Download :size="18" />
      <div>
        <b>{{ t('发现新版本', 'Update available') }} · {{ updatePrompt.tag }}</b>
        <template v-if="updating">
          <small>{{ progressText }}</small>
          <progress :value="progress ? Math.min(100, progress) : undefined" max="100" :aria-label="progressText" />
        </template>
        <small v-else-if="updateError" class="update-error">{{ updateError }}</small>
        <small v-else>{{ updatePrompt.prerelease ? t('预发行版', 'Pre-release') : t('正式版', 'Stable') }}
          · {{ usesInstaller(updatePrompt) ? t('下载后确认覆盖安装', 'Confirm in setup after download') : t('安装后自动重启', 'Restarts after installation') }}</small>
      </div>
      <button v-if="!updating" type="button" class="download" @click="beginUpdate(updatePrompt)">
        {{ updateError ? t('重试', 'Retry') : t('立即更新', 'Update now') }}
      </button>
      <button v-if="!updating" type="button" :aria-label="t('关闭', 'Close')" @click="resetPrompt">
        <X :size="16" />
      </button>
    </aside>
    <Transition name="toast">
      <div v-if="notice" class="message" role="status"><Check :size="17" />{{ notice }}</div>
    </Transition>
  </div>
</template>

<style scoped>
.update-prompt {
  position: fixed;
  z-index: 20;
  right: 24px;
  bottom: 24px;
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 14px 18px;
  border-radius: 14px;
  color: var(--ink);
  background: var(--card);
  border: 1px solid var(--line);
  box-shadow: 0 8px 32px #102e601f;
  font-size: 13px;
}
.update-prompt > svg { color: var(--brand); }
.update-prompt > div { max-width: 325px; }
.update-prompt .update-error { color: #dc455b; }
.update-prompt progress { display: block; width: 235px; height: 6px; margin-top: 6px; accent-color: var(--brand); }
.download { background: var(--brand); color: white; font-weight: 600; border-radius: 9px; padding: 8px 12px; }
.update-prompt b { display: block; max-width: 34vw; overflow-wrap: anywhere; }
.update-prompt small { font-size: 12px; color: var(--quiet); }
</style>
