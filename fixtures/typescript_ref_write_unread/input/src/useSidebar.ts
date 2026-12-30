import { computed, ref } from 'vue'

export function useSidebar(query: { value: string }) {
  const drawer = ref(false)
  const sidebar = computed<boolean>({
    get: () => (query.value ? query.value === 'true' : drawer.value),
    set: (value: boolean) => {
      drawer.value = value
    },
  })

  function toggle() {
    const value = !sidebar.value
    query.value = query.value ? String(value) : ''
  }

  return { sidebar, toggle }
}
