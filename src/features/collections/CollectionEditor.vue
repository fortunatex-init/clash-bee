<script setup lang="ts">
import { defineAsyncComponent, ref, watch } from 'vue'
import { PencilLine } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import './collections.css'

// 节点页保留弹窗入口，规则页直接使用工作区。
const CollectionWorkspace = defineAsyncComponent(() => import('./CollectionWorkspace.vue'))

const store = useSubscriptionStore()
const dialog = ref<HTMLDialogElement>()
const workspace = ref<InstanceType<typeof CollectionWorkspace>>()
const profileId = ref('')

/** 仅明确打开编辑器时创建工作区，关闭即卸载，明文凭据不进入 Pinia。 */
function open() {
  if (!store.profile) return
  profileId.value = store.profile.id
  dialog.value?.showModal()
}

/** 切换订阅时销毁旧草稿，不会将旧订阅的配置提交给另一份订阅。 */
function close() {
  profileId.value = ''
  dialog.value?.close()
}
watch(() => store.profile?.id, close)
</script>

<template>
  <button
    type="button"
    class="collection-launch"
    :title="t('节点、策略组与代理集合', 'Proxies, groups and proxy providers')"
    :aria-label="t('编辑节点与策略组', 'Edit proxies and groups')"
    @click="open"
  >
    <PencilLine :size="15" />{{ t('编辑', 'Edit') }}
  </button>
  <dialog
    ref="dialog"
    class="collection-dialog ce-host"
    aria-labelledby="collection-title"
    @cancel.prevent="workspace ? workspace.requestClose() : close()"
    @close="profileId = ''"
  >
    <CollectionWorkspace
      v-if="profileId && store.profile"
      ref="workspace"
      :id="profileId"
      :name="store.profile.name"
      @close="close"
    />
  </dialog>
</template>
