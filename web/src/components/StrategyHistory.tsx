import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { QueryMessage } from '@/components/QueryMessage'
import { getStrategyDecisions, getStrategyResults, type Decision } from '@/lib/api'
import { formatDate, formatUSD, shortenAddress } from '@/lib/utils'

const ACTIONS: Record<string, string> = {
  hold: 'Hold',
  rebalance: 'Rebalance',
  close: 'Close',
  collect: 'Collect fees',
}

const OUTCOMES: Record<string, { text: string; style?: string }> = {
  held: { text: 'Nothing to do' },
  delayed: { text: 'Not worth it yet' },
  logged: { text: 'Only logged' },
  simulated: { text: 'Simulated' },
  done: { text: 'Done', style: 'text-green-500' },
  started: { text: 'In progress', style: 'text-yellow-500' },
  failed: { text: 'Failed', style: 'text-red-500' },
  ignored: { text: 'Ignored' },
}

const head = 'pb-3 pr-4 font-medium'
const cell = 'py-3 pr-4'
const number = 'py-3 pr-4 text-right tabular-nums whitespace-nowrap'

function DecisionRow({ decision }: { decision: Decision }) {
  const outcome = OUTCOMES[decision.outcome] ?? { text: decision.outcome }
  const position = decision.new_position_address ?? decision.position_address
  return (
    <tr className="border-b align-top last:border-0">
      <td className={`${cell} whitespace-nowrap`}>
        {ACTIONS[decision.action] ?? decision.action}
        <p className={`text-xs ${outcome.style ?? 'text-muted-foreground'}`}>{outcome.text}</p>
      </td>
      <td className={`${cell} min-w-48 wrap-anywhere`}>
        {decision.reason}
        {decision.detail && <p className="mt-1 text-muted-foreground">{decision.detail}</p>}
      </td>
      <td className={`${cell} font-mono`}>
        <Link to={`/positions/${position}`} className="hover:text-primary">
          {shortenAddress(position)}
        </Link>
      </td>
      <td className="py-3 whitespace-nowrap">
        {formatDate(decision.last_at)}
        {decision.times > 1 && (
          <p className="text-xs text-muted-foreground">
            {decision.times} times since {formatDate(decision.first_at)}
          </p>
        )}
      </td>
    </tr>
  )
}

/** What the strategy decided, and why. */
export function StrategyDecisions({ id }: { id: string }) {
  const { data, error } = useQuery({
    queryKey: ['strategy-decisions', id],
    queryFn: () => getStrategyDecisions(id),
    refetchInterval: 30000,
  })

  return (
    <Card>
      <CardHeader>
        <CardTitle>Decisions</CardTitle>
      </CardHeader>
      <CardContent>
        {!data ? (
          <QueryMessage error={error} />
        ) : data.decisions.length === 0 ? (
          <p className="py-8 text-center text-muted-foreground">
            No decisions yet. A running strategy makes one for each of your positions in its pool.
          </p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-sm">
              <thead>
                <tr className="border-b text-left text-muted-foreground">
                  <th className={head}>Decision</th>
                  <th className={head}>Why</th>
                  <th className={head}>Position</th>
                  <th className="pb-3 font-medium">Last Time</th>
                </tr>
              </thead>
              <tbody>
                {data.decisions.map((decision) => (
                  <DecisionRow key={decision.id} decision={decision} />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </CardContent>
    </Card>
  )
}

/** What the positions made until they were closed or changed. */
export function StrategyResults({ id }: { id: string }) {
  const { data, error } = useQuery({
    queryKey: ['strategy-results', id],
    queryFn: () => getStrategyResults(id),
    refetchInterval: 30000,
  })

  return (
    <Card>
      <CardHeader>
        <CardTitle>Realized PnL</CardTitle>
      </CardHeader>
      <CardContent>
        {!data ? (
          <QueryMessage error={error} />
        ) : data.results.length === 0 ? (
          <p className="py-8 text-center text-muted-foreground">
            Nothing yet. A position is added here when it is closed, or its liquidity changes.
          </p>
        ) : (
          <div className="overflow-x-auto">
            <table className="w-full text-sm">
              <thead>
                <tr className="border-b text-left text-muted-foreground">
                  <th className={head}>Position</th>
                  <th className={`${head} text-right`}>Net PnL</th>
                  <th className={`${head} text-right`}>Start Value</th>
                  <th className={`${head} text-right`}>End Value</th>
                  <th className={`${head} text-right`}>Fees</th>
                  <th className={`${head} text-right`}>Rewards</th>
                  <th className="pb-3 font-medium">Dates</th>
                </tr>
              </thead>
              <tbody>
                {data.results.map((result) => (
                  <tr
                    key={`${result.position_address} ${result.since}`}
                    className="border-b align-top last:border-0"
                  >
                    <td className={`${cell} font-mono`}>{shortenAddress(result.position_address)}</td>
                    <td
                      className={`${number} ${
                        parseFloat(result.net_pnl_usd) >= 0 ? 'text-green-500' : 'text-red-500'
                      }`}
                    >
                      {formatUSD(result.net_pnl_usd)}
                    </td>
                    <td className={number}>{formatUSD(result.entry_value_usd)}</td>
                    <td className={number}>{formatUSD(result.exit_value_usd)}</td>
                    <td className={number}>{formatUSD(result.fees_usd)}</td>
                    <td className={number}>{formatUSD(result.rewards_usd)}</td>
                    <td className="py-3 whitespace-nowrap">
                      {formatDate(result.until)}
                      <p className="text-xs text-muted-foreground">
                        since {formatDate(result.since)}
                      </p>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            {data.total > data.results.length && (
              <p className="pt-3 text-xs text-muted-foreground">
                The last {data.results.length} of {data.total}.
              </p>
            )}
          </div>
        )}
      </CardContent>
    </Card>
  )
}
