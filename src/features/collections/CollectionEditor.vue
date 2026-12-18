<script setup lang="ts">
import { ref, watch } from 'vue'
import { PencilLine } from '@lucide/vue'
import { t } from '@/lib/i18n'
import { useSubscriptionStore } from '@/features/subscriptions/store'
import CollectionWorkspace from './CollectionWorkspace.vue'
import './collections.css'

const props = defineProps<{ rules?: boolean }>()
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
    :title="
      rules
        ? t('分流规则、规则集合与子规则', 'Rules, rule providers and sub-rules')
        : t('节点、策略组与代理集合', 'Proxies, groups and proxy providers')
    "
    :aria-label="
      props.rules ? t('编辑分流规则', 'Edit rules') : t('编辑节点与策略组', 'Edit proxies and groups')
    "
    @click="open"
  >
    <PencilLine :size="15" />{{ t('编辑', 'Edit') }}
  </button>
  <dialog
    ref="dialog"
    class="collection-dialog"
    aria-labelledby="collection-title"
    @cancel.prevent="workspace?.requestClose()"
    @close="profileId = ''"
  >
    <CollectionWorkspace
      v-if="profileId && store.profile"
      ref="workspace"
      :id="profileId"
      :name="store.profile.name"
      :rules="props.rules"
      @close="close"
    />
  </dialog>
</template>
