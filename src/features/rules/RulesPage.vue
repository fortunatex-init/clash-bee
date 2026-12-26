<script setup lang="ts">
import { useSubscriptionStore } from '@/features/subscriptions/store'
import CollectionWorkspace from '@/features/collections/CollectionWorkspace.vue'
import '@/features/collections/collections.css'
import './workspace.css'

const store = useSubscriptionStore()
</script>

<template>
  <CollectionWorkspace
    v-if="store.profile"
    :key="store.profile.id"
    :id="store.profile.id"
    :name="store.profile.name"
    :profile="store.profile"
  />
</template>
