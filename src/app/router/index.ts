import { t } from '@/lib/i18n'
import { watchEffect } from 'vue'
import { createRouter, createWebHashHistory } from 'vue-router'
import {
  Cable,
  ChartNoAxesColumn,
  Cloud,
  FileText,
  Globe2,
  LayoutGrid,
  SlidersHorizontal,
  Waypoints,
} from '@lucide/vue'
import OverviewPage from '@/features/overview/OverviewPage.vue'
import SubscriptionsPage from '@/features/subscriptions/SubscriptionsPage.vue'

/** 概览和订阅管理共用订阅卡片，其余页面首次进入时再加载，导航图标始终可用。 */
export const pages = [
  {
    path: '/',
    name: 'overview',
    component: OverviewPage,
    meta: { title: '运行概览', icon: LayoutGrid },
  },
  {
    path: '/nodes',
    name: 'nodes',
    component: () => import('@/features/nodes/NodesPage.vue'),
    meta: { title: '代理节点', icon: Globe2 },
  },
  {
    path: '/subscriptions',
    name: 'subscriptions',
    component: SubscriptionsPage,
    meta: { title: '订阅管理', icon: Cloud },
  },
  {
    path: '/rules',
    name: 'rules',
    component: () => import('@/features/rules/RulesPage.vue'),
    meta: { title: '分流规则', icon: Waypoints },
  },
  {
    path: '/connections',
    name: 'connections',
    component: () => import('@/features/connections/ConnectionsPage.vue'),
    meta: { title: '连接管理', icon: Cable },
  },
  {
    path: '/traffic',
    name: 'traffic',
    component: () => import('@/features/traffic/TrafficPage.vue'),
    meta: { title: '流量统计', icon: ChartNoAxesColumn },
  },
  {
    path: '/logs',
    name: 'logs',
    component: () => import('@/features/logs/LogsPage.vue'),
    meta: { title: '日志管理', icon: FileText },
  },
  {
    path: '/overrides',
    name: 'overrides',
    component: () => import('@/features/overrides/OverridesPage.vue'),
    meta: { title: '应用设置', icon: SlidersHorizontal },
  },
] as const

/** 启动页仅接受侧栏里已有的页面名。 */
export type PageName = (typeof pages)[number]['name']

export const router = createRouter({
  history: createWebHashHistory(),
  routes: [...pages, { path: '/:pathMatch(.*)*', redirect: '/' }],
  scrollBehavior: (to, from, position) => position ?? (to.path !== from.path ? { top: 0 } : false),
})

// 语言切换无需更改路由，浏览器标题也应立即刷新。
watchEffect(() => {
  const title = router.currentRoute.value.meta.title
  document.title = typeof title === 'string' ? t(title) + ' · Clash Bee' : 'Clash Bee'
})
