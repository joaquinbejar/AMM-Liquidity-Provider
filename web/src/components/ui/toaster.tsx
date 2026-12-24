import { X } from 'lucide-react'
import { dismiss, useToasts } from '@/hooks/use-toast'

export function Toaster() {
  const toasts = useToasts()

  return (
    <div role="status" className="fixed bottom-0 right-0 z-50 flex flex-col gap-2 p-4 max-w-md">
      {toasts.map((toast) => (
        <div
          key={toast.id}
          className={`flex items-start gap-3 rounded-lg border p-4 shadow-lg ${
            toast.variant === 'destructive'
              ? 'bg-destructive text-destructive-foreground'
              : 'bg-background text-foreground'
          }`}
        >
          <div className="flex-1 min-w-0 break-words">
            {toast.title && <div className="font-semibold first-letter:uppercase">{toast.title}</div>}
            {toast.description && <div className="text-sm">{toast.description}</div>}
          </div>
          <button type="button" aria-label="Dismiss" onClick={() => dismiss(toast.id)}>
            <X className="h-4 w-4" />
          </button>
        </div>
      ))}
    </div>
  )
}
