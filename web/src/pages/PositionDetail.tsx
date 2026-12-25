import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useParams, Link } from 'react-router'
import { ArrowLeft, DollarSign, Minus, Plus, RefreshCw, X } from 'lucide-react'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { ConfirmButton } from '@/components/ui/confirm-button'
import { DecreaseForm, IncreaseForm, RebalanceForm } from '@/components/PositionForms'
import { QueryMessage } from '@/components/QueryMessage'
import { useAction } from '@/hooks/use-action'
import { getPosition, closePosition, collectFees } from '@/lib/api'
import { formatUSD, formatPercent, shortenAddress, formatDate } from '@/lib/utils'

export default function PositionDetail() {
  const { address = '' } = useParams<{ address: string }>()
  const [form, setForm] = useState<'increase' | 'decrease' | 'rebalance'>()
  const closeForm = () => setForm(undefined)

  const { data: position, error } = useQuery({
    queryKey: ['position', address],
    queryFn: () => getPosition(address),
    refetchInterval: 30000,
  })

  const refresh = ['position', 'positions', 'portfolio-analytics', 'operations']
  const close = useAction(closePosition, { refresh })
  const collect = useAction(collectFees, { refresh })

  if (!position) {
    return <QueryMessage error={error} notFound="Position not found" />
  }

  return (
    <div className="space-y-6">
      <div className="flex items-center gap-4">
        <Button variant="ghost" size="icon" asChild>
          <Link to="/positions" aria-label="Back to positions">
            <ArrowLeft className="h-4 w-4" />
          </Link>
        </Button>
        <h1 className="text-3xl font-bold">Position Details</h1>
      </div>

      <div className="grid gap-6 md:grid-cols-2">
        <Card>
          <CardHeader>
            <CardTitle>Position Info</CardTitle>
          </CardHeader>
          <CardContent className="space-y-4">
            <div className="flex justify-between">
              <span className="text-muted-foreground">Address</span>
              <span className="font-mono">{shortenAddress(position.address, 8)}</span>
            </div>
            <div className="flex justify-between">
              <span className="text-muted-foreground">Pool</span>
              <Link to={`/pools/${position.pool_address}`} className="font-mono hover:text-primary">
                {shortenAddress(position.pool_address, 8)}
              </Link>
            </div>
            <div className="flex justify-between">
              <span className="text-muted-foreground">Tick Range</span>
              <span>{position.tick_lower} → {position.tick_upper}</span>
            </div>
            <div className="flex justify-between">
              <span className="text-muted-foreground">Liquidity</span>
              <span>{position.liquidity}</span>
            </div>
            <div className="flex justify-between">
              <span className="text-muted-foreground">In Range</span>
              <span className={position.in_range ? 'text-green-500' : 'text-yellow-500'}>
                {position.in_range ? 'Yes' : 'No'}
              </span>
            </div>
            {position.created_at && (
              <div className="flex justify-between">
                <span className="text-muted-foreground">Created</span>
                <span>{formatDate(position.created_at)}</span>
              </div>
            )}
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle>Performance</CardTitle>
          </CardHeader>
          <CardContent className="space-y-4">
            {!position.pnl && (
              <p className="text-muted-foreground">No USD prices for these tokens yet.</p>
            )}
            {position.pnl && (
              <>
                <div className="flex justify-between">
                  <span className="text-muted-foreground">Value</span>
                  <span className="font-bold">{formatUSD(position.value_usd ?? '0')}</span>
                </div>
                <div className="flex justify-between">
                  <span className="text-muted-foreground">Net PnL</span>
                  <span className={parseFloat(position.pnl.net_pnl_pct) >= 0 ? 'text-green-500' : 'text-red-500'}>
                    {formatUSD(position.pnl.net_pnl_usd)} ({formatPercent(position.pnl.net_pnl_pct)})
                  </span>
                </div>
                <div className="flex justify-between">
                  <span className="text-muted-foreground">Fees Earned</span>
                  <span className="text-green-500">{formatUSD(position.pnl.fees_earned_usd)}</span>
                </div>
                <div className="flex justify-between">
                  <span className="text-muted-foreground">Pending Fees</span>
                  <span className="text-green-500">{formatUSD(position.pnl.pending_fees_usd)}</span>
                </div>
                <div className="flex justify-between">
                  <span className="text-muted-foreground">Rewards Earned</span>
                  <span className="text-green-500">{formatUSD(position.pnl.rewards_earned_usd)}</span>
                </div>
                <div className="flex justify-between">
                  <span className="text-muted-foreground">Pending Rewards</span>
                  <span className="text-green-500">{formatUSD(position.pnl.pending_rewards_usd)}</span>
                </div>
                <div className="flex justify-between">
                  <span className="text-muted-foreground">Impermanent Loss</span>
                  <span className="text-yellow-500">{formatPercent(position.pnl.il_pct)}</span>
                </div>
                <p className="text-xs text-muted-foreground">
                  PnL, earned fees, rewards and IL count since{' '}
                  {position.pnl.tracked_since ? `${formatDate(position.pnl.tracked_since)}, when` : 'the moment when'}{' '}
                  tracking started or the liquidity last changed.
                  {position.pnl.valued_at && ` Prices from ${formatDate(position.pnl.valued_at)}.`}
                </p>
              </>
            )}
          </CardContent>
        </Card>
      </div>

      <Card>
        <CardHeader>
          <CardTitle>Actions</CardTitle>
        </CardHeader>
        <CardContent className="flex flex-wrap gap-4">
          <ConfirmButton
            question="Collect the pending fees?"
            onConfirm={() => collect.mutate(address)}
            disabled={collect.isPending}
          >
            <DollarSign className="h-4 w-4 mr-2" />
            {collect.isPending ? 'Collecting...' : 'Collect Fees'}
          </ConfirmButton>
          <Button variant="outline" onClick={() => setForm('increase')} disabled={form === 'increase'}>
            <Plus className="h-4 w-4 mr-2" />
            Add
          </Button>
          <Button variant="outline" onClick={() => setForm('decrease')} disabled={form === 'decrease'}>
            <Minus className="h-4 w-4 mr-2" />
            Remove
          </Button>
          <Button variant="outline" onClick={() => setForm('rebalance')} disabled={form === 'rebalance'}>
            <RefreshCw className="h-4 w-4 mr-2" />
            Rebalance
          </Button>
          <ConfirmButton
            variant="destructive"
            question="Withdraw everything and close the position?"
            onConfirm={() => close.mutate(address)}
            disabled={close.isPending}
          >
            <X className="h-4 w-4 mr-2" />
            {close.isPending ? 'Closing...' : 'Close Position'}
          </ConfirmButton>
          {form === 'increase' && <IncreaseForm position={position} onDone={closeForm} />}
          {form === 'decrease' && <DecreaseForm position={position} onDone={closeForm} />}
          {form === 'rebalance' && <RebalanceForm position={position} onDone={closeForm} />}
        </CardContent>
      </Card>
    </div>
  )
}
