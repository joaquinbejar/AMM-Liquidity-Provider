import { useQuery } from '@tanstack/react-query'
import { useNavigate, useParams, Link } from 'react-router'
import { ArrowLeft, Play, Square, Trash2 } from 'lucide-react'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { ConfirmButton } from '@/components/ui/confirm-button'
import { QueryMessage, Row } from '@/components/QueryMessage'
import { StrategyDecisions, StrategyResults } from '@/components/StrategyHistory'
import { useAction } from '@/hooks/use-action'
import {
  deleteStrategy,
  getStrategy,
  getStrategyPerformance,
  startStrategy,
  stopStrategy,
} from '@/lib/api'
import { STRATEGY_TYPES } from '@/lib/strategies'
import { formatDate, formatPercent, formatUSD, shortenAddress } from '@/lib/utils'

export default function StrategyDetail() {
  const { id = '' } = useParams<{ id: string }>()
  const navigate = useNavigate()

  const { data: strategy, error } = useQuery({
    queryKey: ['strategy', id],
    queryFn: () => getStrategy(id),
  })
  const { data: performance } = useQuery({
    queryKey: ['strategy-performance', id],
    queryFn: () => getStrategyPerformance(id),
    refetchInterval: 30000,
  })

  const refresh = ['strategies', 'strategy', 'strategy-performance']
  const start = useAction(startStrategy, { refresh })
  const stop = useAction(stopStrategy, { refresh })
  const remove = useAction(deleteStrategy, {
    refresh: ['strategies'],
    onSuccess: () => navigate('/strategies'),
  })

  if (!strategy) {
    return <QueryMessage error={error} notFound="Strategy not found" />
  }

  const { parameters } = strategy
  const threshold = parameters.rebalance_threshold_pct ?? 5
  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center gap-4">
        <Button variant="ghost" size="icon" asChild>
          <Link to="/strategies" aria-label="Back to strategies">
            <ArrowLeft className="h-4 w-4" />
          </Link>
        </Button>
        <h1 className="text-3xl font-bold">{strategy.name}</h1>
        <span
          className={`px-2 py-1 rounded-full text-xs font-medium ${
            strategy.running ? 'bg-green-500/10 text-green-500' : 'bg-muted text-muted-foreground'
          }`}
        >
          {strategy.running ? 'Running' : 'Stopped'}
        </span>
        <div className="flex-1" />
        {strategy.running ? (
          <Button variant="outline" onClick={() => stop.mutate(id)} disabled={stop.isPending}>
            <Square className="h-4 w-4 mr-2" />
            Stop
          </Button>
        ) : (
          <Button onClick={() => start.mutate(id)} disabled={start.isPending}>
            <Play className="h-4 w-4 mr-2" />
            Start
          </Button>
        )}
        <ConfirmButton
          variant="destructive"
          question={strategy.running ? 'Stop and delete the strategy?' : 'Delete the strategy?'}
          onConfirm={() => remove.mutate(id)}
          disabled={remove.isPending}
        >
          <Trash2 className="h-4 w-4 mr-2" />
          Delete
        </ConfirmButton>
      </div>

      {strategy.description && <p className="text-muted-foreground">{strategy.description}</p>}

      <div className="grid gap-6 md:grid-cols-2">
        <Card>
          <CardHeader>
            <CardTitle>Configuration</CardTitle>
          </CardHeader>
          <CardContent className="space-y-4">
            <Row label="Type">{STRATEGY_TYPES[strategy.strategy_type].name}</Row>
            <Row label="Pool">
              <Link to={`/pools/${strategy.pool_address}`} className="font-mono text-sm hover:text-primary">
                {shortenAddress(strategy.pool_address, 8)}
              </Link>
            </Row>
            {strategy.strategy_type !== 'static_range' && (
              <>
                <Row label="Range Width">{parameters.range_width_pct ?? 10}%</Row>
                <Row label="Time Between Changes">
                  {parameters.min_rebalance_interval_hours ?? 24}h
                </Row>
              </>
            )}
            {strategy.strategy_type === 'threshold' && (
              <Row label="Distance to the Center">{threshold}%</Row>
            )}
            {strategy.strategy_type === 'il_limit' && (
              <Row label="Impermanent Loss">{threshold}%</Row>
            )}
            <Row label="Closes a Position With an Impermanent Loss Of">
              {parameters.max_il_pct ? `${parameters.max_il_pct}%` : 'No limit'}
            </Row>
            <Row label="Closes Everything With a Loss Of">
              {parameters.max_loss_usd ? formatUSD(parameters.max_loss_usd) : 'No limit'}
            </Row>
            <Row label="Collects Fees Over">
              {formatUSD(parameters.min_fees_to_collect_usd ?? 10)}
            </Row>
            <Row label="Decisions">
              {!strategy.auto_execute
                ? 'Only logged'
                : strategy.dry_run
                  ? 'Simulated'
                  : 'Executed, unless the server is in dry run'}
            </Row>
            <Row label="Updated">{formatDate(strategy.updated_at)}</Row>
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle>Performance</CardTitle>
          </CardHeader>
          <CardContent className="space-y-4">
            {performance ? (
              <>
                <Row label="Positions">
                  {performance.positions}
                  {performance.unvalued_positions > 0 &&
                    ` (${performance.unvalued_positions} without price)`}
                </Row>
                <Row label="Value">{formatUSD(performance.total_value_usd)}</Row>
                <Row label="PnL of Open Positions">
                  {formatUSD(performance.open_pnl_usd)} ({formatPercent(performance.open_pnl_pct)})
                </Row>
                <Row label="Realized PnL">{formatUSD(performance.realized_pnl_usd)}</Row>
                <Row label="Transactions and Swaps">
                  {formatUSD(-parseFloat(performance.total_costs_usd))}
                </Row>
                <Row label="Total PnL">
                  <span className="font-bold">{formatUSD(performance.total_pnl_usd)}</span>
                </Row>
                {performance.pnl_since_start_usd && (
                  <Row label="Since It Was Started">
                    {formatUSD(performance.pnl_since_start_usd)}
                  </Row>
                )}
                <Row label="Fees">{formatUSD(performance.total_fees_usd)}</Row>
                <Row label="Rewards">{formatUSD(performance.total_rewards_usd)}</Row>
                <Row label="Impermanent Loss">{formatPercent(performance.total_il_pct)}</Row>
                <Row label="Rebalances">{performance.rebalance_count}</Row>
                <p className="text-xs text-muted-foreground">
                  Your positions in this pool since tracking started, open or not. The PnL already
                  includes the fees and rewards.
                </p>
              </>
            ) : (
              <p className="text-muted-foreground">Loading...</p>
            )}
          </CardContent>
        </Card>
      </div>

      <StrategyDecisions id={id} />
      <StrategyResults id={id} />
    </div>
  )
}
