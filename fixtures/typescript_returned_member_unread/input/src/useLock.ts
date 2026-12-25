import { useState } from 'react'

export function useLock() {
  const [count, setCount] = useState(0)
  const [locked, setLocked] = useState(false)

  const bump = () => {
    setCount(count + 1)
  }

  return { count, locked, bump }
}
