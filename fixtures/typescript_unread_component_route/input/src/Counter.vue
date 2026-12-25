<script setup lang="ts">
import { computed } from 'vue'
import { formatLabel } from './label'

const props = defineProps<{ count: number }>()
const label = computed(() => formatLabel(props.count))
</script>

<template>
  <p class="label">{{ label }}</p>
</template>
