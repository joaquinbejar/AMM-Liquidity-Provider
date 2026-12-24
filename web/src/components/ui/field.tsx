import type { ComponentProps, ReactNode } from 'react'

const control = 'w-full px-3 py-2 rounded-md border bg-background text-sm'

function Field({ label, hint, children }: { label: string; hint?: string; children: ReactNode }) {
  return (
    <label className="block space-y-1">
      <span className="block text-sm font-medium">{label}</span>
      {children}
      {hint && <span className="block text-xs text-muted-foreground">{hint}</span>}
    </label>
  )
}

export function InputField({
  label,
  hint,
  ...props
}: ComponentProps<'input'> & { label: string; hint?: string }) {
  return (
    <Field label={label} hint={hint}>
      <input {...props} className={control} />
    </Field>
  )
}

export function SelectField({
  label,
  hint,
  ...props
}: ComponentProps<'select'> & { label: string; hint?: string }) {
  return (
    <Field label={label} hint={hint}>
      <select {...props} className={control} />
    </Field>
  )
}
