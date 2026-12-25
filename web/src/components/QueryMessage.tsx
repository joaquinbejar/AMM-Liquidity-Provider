import { Link } from 'react-router'
import { ApiError } from '@/lib/api'

/** What to show while there is no data: loading, or why it failed. */
export function QueryMessage({ error, notFound }: { error: Error | null; notFound?: string }) {
  if (!error) {
    return <p className="py-8 text-center text-muted-foreground">Loading...</p>
  }
  const status = error instanceof ApiError ? error.status : undefined
  return (
    <p role="alert" className="py-8 text-center text-muted-foreground">
      {status === 401 ? (
        <>
          The server needs an API key. Set it in{' '}
          <Link to="/settings" className="underline">
            Settings
          </Link>
          .
        </>
      ) : status === 404 && notFound ? (
        notFound
      ) : (
        `Cannot load the data: ${error.message}`
      )}
    </p>
  )
}

/** A name and its value. */
export function Row({ label, children }: { label: string; children: React.ReactNode }) {
  return (
    <div className="flex justify-between gap-4">
      <span className="text-muted-foreground">{label}</span>
      <span className="text-right break-words">{children}</span>
    </div>
  )
}
