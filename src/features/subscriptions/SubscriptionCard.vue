<script setup lang="ts">
import { t, count, locale } from '@/lib/i18n'
import { computed, ref } from 'vue'
import { useIntervalFn } from '@vueuse/core'
import { ChevronRight, Cloud, CloudCheck, RefreshCw, Ellipsis, Clock3 } from '@lucide/vue'
import { Button } from '@/components/ui/button'
import SubscriptionActions from './SubscriptionActions.vue'
import type { Subscription } from '@/types/subscription'
import ImportSubscription from './ImportSubscription.vue'
import { useSubscriptionStore } from './store'

const props = defineProps<{ summary?: boolean }>()
const store = useSubscriptionStore()
// 保持概览打开时也能跨过七天提醒阈值，订阅列表不需要计时。
const now = ref(Date.now())
if (props.summary) {
  useIntervalFn(() => {
    now.value = Date.now()
  }, 60_000)
}
const actions = ref<InstanceType<typeof SubscriptionActions>>()

/** 仅双击卡片本体或在卡片焦点上按回车时切换，内部控件保持各自行为。 */
function activate(event: MouseEvent | KeyboardEvent, profile: Subscription) {
  if (event.target instanceof Element && event.target.closest('button,input,dialog')) return
  if (profile.id !== store.activeId) void store.config.set('activeProfile', profile.id)
}

/** 根据实际字节数选择显示单位，避免小额流量被四舍五入成零。 */
function volume(bytes: number | null) {
  if (bytes == null) return t('未提供')
  const units = ['B', 'KB', 'MB', 'GB', 'TB', 'PB']
  const unit = Math.min(units.length - 1, Math.floor(Math.log(Math.max(1, bytes)) / Math.log(1024)))
  return Number((bytes / 1024 ** unit).toFixed(2)) + ' ' + units[unit]
}

/** 更新记录精确到分钟，到期日使用本机时区。 */
function stamp(seconds: number, clock = false) {
  const date = new Date(seconds * 1000)
  return (
    date.toLocaleDateString(locale.value === 'zh' ? 'zh-CN' : 'en-GB') +
    (clock ? ' ' + date.toTimeString().slice(0, 5) : '')
  )
}

/** 自定义周期为零表示主动关闭，跟随订阅时服务商以后仍可提供周期。 */
function periodLabel(profile: Subscription) {
  if (profile.customMinutes === 0) return t('自动更新关闭')
  const minutes = profile.customMinutes ?? profile.serverMinutes
  return minutes
    ? minutes + ' ' + t('分钟')
    : t('跟随订阅') + ' · ' + t('未指定周期')
}

// 恢复没有当前订阅的备份后，概览不应从列表中擅自选取第一项。
const visibleProfiles = computed(() => {
  if (!props.summary) return store.profiles
  return store.profile ? [store.profile] : []
})
const rows = computed(() =>
  visibleProfiles.value.map((profile) => {
    const { used, total, expire } = profile.usage
    const ratio = total && used !== null ? used / total : null
    const expires = expire ? stamp(expire) : null
    // 概览与订阅列表都按原始字节数判断超额，刚好用满不算超额。
    const overQuota = total !== null && total > 0 && used !== null && used > total
    const percent = ratio === null ? null : Number((ratio * 100).toFixed(1))
    const warning =
      props.summary &&
      !overQuota &&
      ratio !== null &&
      (ratio >= 0.9 || (!!expire && expire * 1000 <= now.value + 7 * 86_400_000))
    return {
      profile,
      nodes: store.nodeCount(profile),
      online: profile.source === 'url',
      period: periodLabel(profile),
      id: profile.id,
      name: profile.name,
      updated: stamp(profile.updatedAt, true),
      used: volume(used),
      total: volume(total),
      percent,
      overQuota,
      overQuotaLabel: overQuota ? `${t('已超额')} · ${percent}%` : undefined,
      warning,
      expires: expires ? t(expires + ' 到期', 'Expires ' + expires) : null,
      hasUsage: used != null || total != null,
      active: profile.id === store.activeId,
      updating: store.updating === profile.id,
    }
  }),
)
</script>

<template>
  <section :class="summary ? 'panel profile' : 'collection'">
    <div class="section-title">
      <h2>
        {{ summary ? t('当前订阅') : t('我的订阅')
        }}<small v-if="!summary">{{ count(rows.length + store.unavailableProfiles.length, '订阅') }}</small>
      </h2>
      <div class="profile-actions">
        <ImportSubscription :compact="summary" />
        <button v-if="summary" class="go-link" @click="$router.push('/subscriptions')">
          {{ t('管理订阅') }} <ChevronRight :size="15" />
        </button>
      </div>
    </div>
    <div :class="{ 'card-grid': !summary }">
      <template v-if="!summary">
        <article v-for="row in store.unavailableProfiles" :key="row.id" class="mini-card unavailable">
          <h3 class="profile-name" :title="row.name">{{ row.name }}</h3>
          <p>
            {{
              t(
                '无法读取订阅或本地设置，请检查文件或重新导入。',
                'Cannot read this profile or its settings. Check the files or import it again.',
              )
            }}
          </p>
          <div class="row-actions">
            <Button
              v-if="row.source === 'url'"
              variant="outline"
              :disabled="store.busy"
              @click="store.refresh(row.id)"
            >
              <RefreshCw :class="{ spinning: store.updating === row.id }" />
              {{ t('重新下载', 'Download again') }}
            </Button>
            <Button variant="outline" :disabled="store.busy" @click="actions?.removeUnavailable(row)">
              {{ t('删除订阅') }}
            </Button>
          </div>
        </article>
      </template>
      <article
        v-for="row in rows"
        :key="row.id"
        :tabindex="summary ? undefined : 0"
        :aria-label="row.name"
        :title="summary ? undefined : row.active ? t('当前订阅') : t('双击切换订阅')"
        @contextmenu.prevent="actions?.open($event, row.profile)"
        @dblclick="activate($event, row.profile)"
        @keydown.enter.self.prevent="activate($event, row.profile)"
        @keydown.shift.f10.prevent="actions?.open($event, row.profile)"
        :class="summary ? 'sub-body' : ['mini-card', { active: row.active }]"
      >
        <div class="sub-name">
          <span class="cloudbox">
            <Transition name="cloud">
              <component :is="row.active ? CloudCheck : Cloud" :size="summary ? 25 : 20" />
            </Transition>
          </span>
          <div>
            <h3>
              <span class="profile-name" :title="row.name">{{ row.name }}</span>
              <Transition name="badge">
                <span v-if="row.active" class="tag">{{ t('使用中') }}</span>
              </Transition>
            </h3>
            <p>
              <span>{{ t(summary ? '上次更新' : '更新于') }} {{ row.updated }}</span>
              <span v-if="summary && row.expires" class="due">{{ row.expires }}</span>
              <template v-else-if="row.hasUsage"> · {{ count(row.nodes, '节点') }}</template>
            </p>
          </div>
        </div>
        <button
          v-if="!summary"
          class="iconbtn more"
          :aria-label="t('更多操作')"
          aria-haspopup="menu"
          :title="t('更多操作')"
          @click="actions?.open($event, row.profile)"
        >
          <Ellipsis :size="18" />
        </button>
        <div class="usage" v-if="row.hasUsage" :class="{ 'over-quota': row.overQuota }">
          <div>
            <p>
              <strong>{{ row.used }}</strong> / {{ row.total }}
            </p>
            <Transition name="quota">
              <span v-if="row.percent !== null" :key="row.percent"
                :class="{ 'quota-badge': row.overQuota, warning: row.warning }">
                {{ row.overQuotaLabel ?? row.percent + '%' }}
              </span>
            </Transition>
          </div>
          <div
            v-if="row.percent !== null"
            class="meter"
            role="progressbar"
            :aria-label="t('订阅流量')"
            :aria-valuenow="Math.min(row.percent, 100)"
            :aria-valuetext="row.overQuotaLabel"
            aria-valuemin="0"
            aria-valuemax="100"
          >
            <span :style="{ width: Math.min(row.percent, 100) + '%' }" />
          </div>
        </div>
        <div v-else class="usage no-usage">
          {{ count(row.nodes, '节点') }} · {{ count(row.profile.rules.length, '规则') }}
        </div>
        <div class="row-actions">
          <span v-if="!summary" class="expiry">{{
            row.online ? row.expires || t('未提供到期日') : t('本地文件')
          }}</span>
          <button
            v-if="!summary && row.online"
            class="schedule"
            :title="t('订阅设置')"
            :aria-label="t('订阅设置')"
            @click="actions?.configure(row.profile)"
          >
            <Clock3 :size="13" />{{ row.period }}
          </button>
          <span v-if="summary && !row.online" class="small-muted">{{ t('本地文件') }}</span>
          <Button
            v-if="row.online"
            variant="outline"
            class="refresh"
            @click="store.refresh(row.id)"
            :disabled="store.busy"
            :aria-label="t('更新订阅')"
            :title="t('更新订阅')"
          >
            <RefreshCw :class="{ spinning: row.updating }" /><span v-if="summary">{{
              row.updating ? t('更新中') : t('更新')
            }}</span>
          </Button>
        </div>
      </article>
    </div>
    <SubscriptionActions ref="actions" />
  </section>
</template>

<style scoped>
.profile-actions,
.row-actions {
  display: flex;
  align-items: center;
  gap: 14px;
}
.profile-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.sub-name h3 {
  gap: 7px;
}
.tag {
  flex: none;
}
.card-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 305px), 1fr));
  gap: 15px;
  margin-top: 16px;
}
.mini-card {
  position: relative;
  user-select: none;
  background: var(--card);
  border-radius: 16px;
  border: 1px solid var(--line);
  box-shadow: var(--shadow);
  min-width: 0;
  padding: 17px 18px 13px;
}
.mini-card.active {
  border-color: color-mix(in srgb, var(--brand) 64%, var(--line));
  background: linear-gradient(135deg, var(--card) 62%, color-mix(in srgb, var(--tint) 62%, var(--card)));
}
.mini-card .cloudbox {
  width: 37px;
  height: 37px;
  border-radius: 11px;
}
/* 新旧图标与标签不同时占位，避免切换时挤动订阅名。 */
.cloud-leave-active,
.badge-leave-active {
  display: none;
}
/* 订阅卡按 ID 复用，只有实际用量变化才从旧进度过渡，旧标签不参与排版。 */
.quota-leave-active { display: none; }
@media (prefers-reduced-motion: no-preference) {
  .meter span { transition: width .42s cubic-bezier(.2,.8,.25,1); }
  .quota-enter-active { animation: quota-update .28s ease-out; }
  /* 仅在已有卡片切换为当前订阅时播放，首次加载和概览不播放。 */
  .mini-card {
    transition: border-color .28s ease;
  }
  .mini-card.active .cloud-enter-active {
    animation: cloud-settle .42s ease-out;
  }
  /* CloudCheck 的第一条路径从右上向左下绘制，反向描边让勾从左侧起笔。 */
  .mini-card.active .cloud-enter-active :deep(path:first-child) {
    stroke-dasharray: 12;
    animation: draw-check .34s .06s ease-out backwards;
  }
  .mini-card .badge-enter-active {
    animation: badge-pop .36s .08s ease-out backwards;
  }
}
@keyframes quota-update { from { opacity: 0; transform: translateY(3px); } }
@keyframes cloud-settle {
  from { transform: scale(.85); }
  60% { transform: scale(1.08); }
}
@keyframes draw-check {
  from { stroke-dashoffset: -12; }
  to { stroke-dashoffset: 0; }
}
@keyframes badge-pop {
  from { opacity: 0; transform: scale(.8); }
  65% { opacity: 1; transform: scale(1.07); }
}
.mini-card .sub-name {
  gap: 10px;
  margin-right: 28px;
}
.mini-card:focus-visible {
  outline: 2px solid var(--brand);
  outline-offset: 3px;
}
.unavailable p {
  margin: 12px 0;
  color: var(--warning);
}
.mini-card:not(.active, .unavailable):hover {
  border-color: var(--brand);
  cursor: pointer;
}
.more {
  position: absolute;
  top: 14px;
  right: 10px;
  color: var(--quiet);
}
.schedule {
  display: flex;
  align-items: center;
  gap: 4px;
  color: var(--quiet);
  font-size: 12px;
  padding: 5px 3px;
}
.schedule:hover {
  color: var(--brand);
}
.no-usage {
  min-height: 34px;
}
.mini-card .sub-name p {
  font-size: 11px;
}
.mini-card .usage {
  max-width: none;
  margin: 17px 0 13px;
}
.mini-card .meter {
  height: 5px;
  margin-top: 7px;
}
.mini-card .row-actions {
  gap: 7px;
}
.mini-card .refresh {
  min-width: 0;
  height: 29px;
  font-size: 12px;
  padding: 0 10px;
  border-radius: 8px;
}
.mini-card .refresh {
  padding: 0;
  width: 30px;
}
.mini-card .refresh svg {
  width: 14px;
}
.expiry {
  color: var(--quiet);
  font-size: 12px;
  margin-right: auto;
}
.sub-body .sub-name {
  max-width: 50%;
}
.sub-body .sub-name p {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 2px 10px;
}
.due {
  padding-left: 10px;
  border-left: 1px solid var(--line);
  line-height: 1.15;
  color: var(--body);
}
.usage .warning {
  color: var(--warning);
  font-weight: 650;
}
.over-quota > div:first-child {
  flex-wrap: wrap;
  gap: 4px 8px;
}
.quota-badge {
  margin-left: auto;
  padding: 2px 7px;
  border-radius: 6px;
  font-weight: 600;
  white-space: nowrap;
  color: #c4263d;
  background: #fff0f2;
}
.over-quota .meter span {
  background: linear-gradient(90deg, #e3374d, #f56465);
}
.dark .quota-badge {
  color: #ff94a0;
  background: #402432;
}
.dark .over-quota .meter span {
  background: linear-gradient(90deg, #f25168, #ff797b);
}
</style>
