import { defineComponent, h } from 'vue'

export const Badge = defineComponent({
  name: 'Badge',
  props: {
    count: { type: Number, required: true },
  },
  setup(props) {
    return () => {
      if (props.count < 0) return null
      return h('span', { class: 'badge' }, String(props.count))
    }
  },
})
