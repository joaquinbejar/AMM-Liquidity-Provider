import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { ConfirmButton } from '@/components/ui/confirm-button'
import { QueryMessage } from '@/components/QueryMessage'
import { useAction } from '@/hooks/use-action'
import { getOperations, retryOperation, type Operation } from '@/lib/api'
import { formatDate, shortenAddress } from '@/lib/utils'

const STATUS: Record<string, string> = {
  running: 'bg-yellow-500/10 text-yellow-500',
  done: 'bg-green-500/10 text-green-500',
  failed: 'bg-red-500/10 text-red-500',
}

function Status({ operation }: { operation: Operation }) {
  return (
    <span className={`px-2 py-1 rounded-full text-xs font-medium ${STATUS[operation.status] ?? ''}`}>
      {operation.step ? `${operation.status}: ${operation.step}` : operation.status}
    </span>
  )
}

export default function Operations() {
  const { data, error } = useQuery({
    queryKey: ['operations'],
    queryFn: getOperations,
    refetchInterval: 15000,
  })
  const retry = useAction(retryOperation, { refresh: ['operations'] })

  return (
    <div className="space-y-6">
      <h1 className="text-3xl font-bold">Operations</h1>
      <Card>
        <CardHeader>
          <CardTitle>Last Operations</CardTitle>
        </CardHeader>
        <CardContent>
          {!data ? (
            <QueryMessage error={error} />
          ) : data.operations.length === 0 ? (
            <p className="py-8 text-center text-muted-foreground">
              No operations yet. In dry run they are only simulated, and not listed here.
            </p>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full text-sm">
                <thead>
                  <tr className="border-b text-left text-muted-foreground">
                    <th className="pb-3 pr-4 font-medium">Started</th>
                    <th className="pb-3 pr-4 font-medium">Kind</th>
                    <th className="pb-3 pr-4 font-medium">Status</th>
                    <th className="pb-3 pr-4 font-medium">Position</th>
                    <th className="pb-3 pr-4 font-medium">Transactions</th>
                    <th className="pb-3 font-medium">Reason</th>
                  </tr>
                </thead>
                <tbody>
                  {data.operations.map((operation) => {
                    const position = operation.new_position_address ?? operation.position_address
                    return (
                      <tr key={operation.id} className="border-b align-top last:border-0">
                        <td className="py-3 pr-4 whitespace-nowrap">{formatDate(operation.created_at)}</td>
                        <td className="py-3 pr-4">{operation.kind}</td>
                        <td className="py-3 pr-4">
                          <Status operation={operation} />
                          {operation.error && (
                            <p className="mt-2 max-w-md break-words text-muted-foreground">{operation.error}</p>
                          )}
                          {operation.can_retry && (
                            <div className="mt-2">
                              <ConfirmButton
                                size="sm"
                                variant="outline"
                                question="Open the new position with the tokens in the wallet?"
                                onConfirm={() => retry.mutate(operation.id)}
                                disabled={retry.isPending}
                              >
                                Retry
                              </ConfirmButton>
                            </div>
                          )}
                        </td>
                        <td className="py-3 pr-4 font-mono">
                          {position && (
                            <Link to={`/positions/${position}`} className="hover:text-primary">
                              {shortenAddress(position)}
                            </Link>
                          )}
                        </td>
                        <td className="py-3 pr-4 font-mono">
                          {operation.signatures.map((signature) => (
                            <a
                              key={signature}
                              href={`https://solscan.io/tx/${signature}`}
                              target="_blank"
                              rel="noreferrer"
                              className="block hover:text-primary"
                            >
                              {shortenAddress(signature)}
                            </a>
                          ))}
                        </td>
                        <td className="py-3">{operation.reason}</td>
                      </tr>
                    )
                  })}
                </tbody>
              </table>
            </div>
          )}
        </CardContent>
      </Card>
    </div>
  )
}
