import { t } from '@/lib/i18n'
import { watchEffect } from 'vue'
import { createRouter, createWebHashHistory } from 'vue-router'
import LogsPage from '@/features/logs/LogsPage.vue'
import TrafficPage from '@/features/traffic/TrafficPage.vue'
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
import NodesPage from '@/features/nodes/NodesPage.vue'
import SubscriptionsPage from '@/features/subscriptions/SubscriptionsPage.vue'
import RulesPage from '@/features/rules/RulesPage.vue'

/** 侧栏和页面标题共享路由定义。连接管理和设置按需加载，避免首屏解析全部工具与编辑器。 */
export const pages = [
  {
    path: '/',
    name: 'overview',
    component: OverviewPage,
    meta: { title: '运行概览', icon: LayoutGrid },
  },
  { path: '/nodes', name: 'nodes', component: NodesPage, meta: { title: '代理节点', icon: Globe2 } },
  {
    path: '/subscriptions',
    name: 'subscriptions',
    component: SubscriptionsPage,
    meta: { title: '订阅管理', icon: Cloud },
  },
  { path: '/rules', name: 'rules', component: RulesPage, meta: { title: '分流规则', icon: Waypoints } },
  {
    path: '/connections',
    name: 'connections',
    component: () => import('@/features/connections/ConnectionsPage.vue'),
    meta: { title: '连接管理', icon: Cable },
  },
  {
    path: '/traffic',
    name: 'traffic',
    component: TrafficPage,
    meta: { title: '流量统计', icon: ChartNoAxesColumn },
  },
  {
    path: '/logs',
    name: 'logs',
    component: LogsPage,
    meta: { title: '日志管理', icon: FileText },
  },
  {
    path: '/overrides',
    name: 'overrides',
    component: () => import('@/features/overrides/OverridesPage.vue'),
    meta: { title: '应用设置', icon: SlidersHorizontal },
  },
]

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
