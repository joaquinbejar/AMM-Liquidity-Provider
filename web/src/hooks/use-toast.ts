import { useSyncExternalStore } from 'react'

export interface Toast {
  id: string
  title?: string
  description?: string
  variant?: 'default' | 'destructive'
}

const DURATION_MS = 6000

// Shared by the whole application: whoever shows a toast is not who renders it
let toasts: Toast[] = []
let lastId = 0
const listeners = new Set<() => void>()

function update(next: Toast[]) {
  toasts = next
  listeners.forEach((listener) => listener())
}

export function dismiss(id: string) {
  update(toasts.filter((t) => t.id !== id))
}

export function toast(options: Omit<Toast, 'id'>) {
  const id = String(++lastId)
  update([...toasts, { ...options, id }])
  setTimeout(() => dismiss(id), DURATION_MS)
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function useToasts(): Toast[] {
  return useSyncExternalStore(subscribe, () => toasts)
}
