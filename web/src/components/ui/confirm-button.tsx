import { useState } from 'react'
import { Button, type ButtonProps } from './button'

/** A button for actions that cannot be undone: it asks before running them. */
export function ConfirmButton({
  question,
  onConfirm,
  children,
  ...props
}: Omit<ButtonProps, 'onClick'> & { question: string; onConfirm: () => void }) {
  const [asking, setAsking] = useState(false)

  if (!asking) {
    return (
      <Button {...props} onClick={() => setAsking(true)}>
        {children}
      </Button>
    )
  }
  return (
    <div role="alertdialog" aria-label={question} className="flex flex-wrap items-center gap-2">
      <span className="text-sm">{question}</span>
      <Button
        size="sm"
        variant="destructive"
        onClick={() => {
          setAsking(false)
          onConfirm()
        }}
      >
        Yes
      </Button>
      <Button size="sm" variant="outline" autoFocus onClick={() => setAsking(false)}>
        Cancel
      </Button>
    </div>
  )
}
