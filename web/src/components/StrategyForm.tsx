import { useState } from 'react'
import { useNavigate } from 'react-router'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { InputField, SelectField } from '@/components/ui/field'
import { useAction } from '@/hooks/use-action'
import { createStrategy, type StrategyType } from '@/lib/api'
import { STRATEGY_TYPES } from '@/lib/strategies'

export function StrategyForm({ initialPool, onDone }: { initialPool: string; onDone: () => void }) {
  const navigate = useNavigate()
  const [name, setName] = useState('')
  const [pool, setPool] = useState(initialPool)
  const [type, setType] = useState<StrategyType>('threshold')
  const [width, setWidth] = useState('10')
  const [threshold, setThreshold] = useState('5')
  const [interval, setInterval] = useState('24')
  const [maxIl, setMaxIl] = useState('')
  const [maxLoss, setMaxLoss] = useState('')
  const [minFees, setMinFees] = useState('10')
  const [mode, setMode] = useState('watch')
  const create = useAction(createStrategy, {
    refresh: ['strategies'],
    message: () => 'Strategy created. Start it when you are ready.',
    onSuccess: (strategy) => navigate(`/strategies/${strategy.id}`),
  })

  const percent = { type: 'number', min: 0.01, max: 100, step: 'any' }
  const dollars = { type: 'number', min: 0.01, max: 1e9, step: 'any' }
  const usesThreshold = type === 'threshold' || type === 'il_limit'

  return (
    <Card>
      <CardHeader>
        <CardTitle>Create Strategy</CardTitle>
      </CardHeader>
      <CardContent>
        <form
          className="grid gap-4 sm:grid-cols-2"
          onSubmit={(event) => {
            event.preventDefault()
            create.mutate({
              name,
              pool_address: pool,
              strategy_type: type,
              parameters: {
                range_width_pct: width,
                rebalance_threshold_pct: usesThreshold ? threshold : undefined,
                min_rebalance_interval_hours: Number(interval),
                max_il_pct: maxIl || undefined,
                max_loss_usd: maxLoss || undefined,
                min_fees_to_collect_usd: minFees,
              },
              auto_execute: mode !== 'watch',
              dry_run: mode !== 'real',
            })
          }}
        >
          <InputField
            label="Name"
            value={name}
            maxLength={100}
            required
            onChange={(e) => setName(e.target.value)}
          />
          <InputField
            label="Pool address"
            hint="It manages your positions in this pool"
            value={pool}
            required
            onChange={(e) => setPool(e.target.value.trim())}
          />
          <SelectField
            label="Type"
            hint={STRATEGY_TYPES[type].description}
            value={type}
            onChange={(e) => setType(e.target.value as StrategyType)}
          >
            {Object.entries(STRATEGY_TYPES).map(([value, { name }]) => (
              <option key={value} value={value}>
                {name}
              </option>
            ))}
          </SelectField>
          {type !== 'static_range' && (
            <InputField
              label="Range width (%)"
              hint="Total width: 10 is 5% to each side of the price"
              {...percent}
              value={width}
              required
              onChange={(e) => setWidth(e.target.value)}
            />
          )}
          {usesThreshold && (
            <InputField
              label={type === 'threshold' ? 'Distance to the center (%)' : 'Impermanent loss (%)'}
              hint="More than this moves the range"
              {...percent}
              value={threshold}
              required
              onChange={(e) => setThreshold(e.target.value)}
            />
          )}
          {type !== 'static_range' && (
            <InputField
              label={type === 'periodic' ? 'Interval (hours)' : 'Minimum time between changes (hours)'}
              type="number"
              min={type === 'periodic' ? 1 : 0}
              value={interval}
              required
              onChange={(e) => setInterval(e.target.value)}
            />
          )}
          <InputField
            label="Close a position with an impermanent loss of (%)"
            hint="Optional. It starts again after each rebalance"
            {...percent}
            value={maxIl}
            onChange={(e) => setMaxIl(e.target.value)}
          />
          <InputField
            label="Close everything and stop with a loss of (USD)"
            hint="Optional. It counts since the strategy starts, across rebalances and with their costs"
            {...dollars}
            value={maxLoss}
            onChange={(e) => setMaxLoss(e.target.value)}
          />
          <InputField
            label="Collect fees and rewards over (USD)"
            {...dollars}
            value={minFees}
            required
            onChange={(e) => setMinFees(e.target.value)}
          />
          <SelectField
            label="Decisions"
            hint="The dry run of the server always wins"
            value={mode}
            onChange={(e) => setMode(e.target.value)}
          >
            <option value="watch">Only log them</option>
            <option value="simulate">Simulate the transactions</option>
            <option value="real">Execute them with real funds</option>
          </SelectField>
          <div className="flex gap-2 sm:col-span-2">
            <Button type="submit" disabled={create.isPending}>
              {create.isPending ? 'Creating...' : 'Create'}
            </Button>
            <Button type="button" variant="outline" onClick={onDone}>
              Cancel
            </Button>
          </div>
        </form>
      </CardContent>
    </Card>
  )
}
