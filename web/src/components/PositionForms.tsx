import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { InputField } from '@/components/ui/field'
import { QueryMessage } from '@/components/QueryMessage'
import { useAction } from '@/hooks/use-action'
import {
  decreasePosition,
  getPool,
  increasePosition,
  openPosition,
  rebalancePosition,
  type Pool,
  type Position,
} from '@/lib/api'
import { priceToTick, toBaseUnits } from '@/lib/ticks'
import { formatPrice, newId, pairName } from '@/lib/utils'

const usePool = (address: string) =>
  useQuery({
    queryKey: ['pool', address],
    queryFn: () => getPool(address),
    enabled: address.length >= 32,
    retry: false,
  })

/** The ticks of a range of prices, or why it is not valid. */
function rangeOf(lower: string, upper: string, pool: Pool): [number, number] | string {
  if (!(Number(lower) > 0) || !(Number(upper) > 0)) return 'The prices must be positive'
  const ticks: [number, number] = [priceToTick(Number(lower), pool), priceToTick(Number(upper), pool)]
  return ticks[0] < ticks[1] ? ticks : 'The upper price must be above the lower one'
}

function RangeFields({
  pool,
  lower,
  upper,
  onLower,
  onUpper,
}: {
  pool: Pool
  lower: string
  upper: string
  onLower: (value: string) => void
  onUpper: (value: string) => void
}) {
  const number = { type: 'number', min: 0, step: 'any', required: true }
  return (
    <>
      <p className="text-sm text-muted-foreground sm:col-span-2">
        {pairName(pool)}, now at {formatPrice(pool.price)}. Prices are adjusted to the nearest tick.
      </p>
      <InputField label="Lower price" {...number} value={lower} onChange={(e) => onLower(e.target.value)} />
      <InputField label="Upper price" {...number} value={upper} onChange={(e) => onUpper(e.target.value)} />
    </>
  )
}

function AmountFields({
  pool,
  a,
  b,
  onA,
  onB,
}: {
  pool: Pool
  a: string
  b: string
  onA: (value: string) => void
  onB: (value: string) => void
}) {
  const number = { type: 'number', min: 0, step: 'any', required: true }
  return (
    <>
      <InputField
        label={`Maximum ${pool.token_a.symbol ?? 'token A'}`}
        {...number}
        value={a}
        onChange={(e) => onA(e.target.value)}
      />
      <InputField
        label={`Maximum ${pool.token_b.symbol ?? 'token B'}`}
        {...number}
        value={b}
        onChange={(e) => onB(e.target.value)}
      />
    </>
  )
}

export function OpenPositionForm({ initialPool, onDone }: { initialPool: string; onDone: () => void }) {
  const [address, setAddress] = useState(initialPool)
  const [lower, setLower] = useState('')
  const [upper, setUpper] = useState('')
  const [amountA, setAmountA] = useState('')
  const [amountB, setAmountB] = useState('')
  const [slippage, setSlippage] = useState('0.5')
  // Sending the form again after a timeout must not open two positions
  const [operationId] = useState(newId)
  const { data: pool, error } = usePool(address)
  const open = useAction(openPosition, { refresh: ['positions', 'operations'], onSuccess: onDone })

  const range = pool && lower && upper ? rangeOf(lower, upper, pool) : undefined
  const number = { type: 'number', min: 0, step: 'any', required: true }

  return (
    <Card>
      <CardHeader>
        <CardTitle>Open Position</CardTitle>
      </CardHeader>
      <CardContent>
        <form
          className="grid gap-4 sm:grid-cols-2"
          onSubmit={(event) => {
            event.preventDefault()
            if (!pool || !Array.isArray(range)) return
            open.mutate({
              pool_address: address,
              tick_lower: range[0],
              tick_upper: range[1],
              amount_a: toBaseUnits(Number(amountA), pool.token_a.decimals),
              amount_b: toBaseUnits(Number(amountB), pool.token_b.decimals),
              slippage_tolerance_bps: Math.round(Number(slippage) * 100),
              operation_id: operationId,
            })
          }}
        >
          <div className="sm:col-span-2">
            <InputField
              label="Pool address"
              value={address}
              onChange={(e) => setAddress(e.target.value.trim())}
              required
            />
          </div>
          {pool ? (
            <>
              <RangeFields pool={pool} lower={lower} upper={upper} onLower={setLower} onUpper={setUpper} />
              <AmountFields pool={pool} a={amountA} b={amountB} onA={setAmountA} onB={setAmountB} />
              <InputField
                label="Maximum slippage (%)"
                {...number}
                max={10}
                value={slippage}
                onChange={(e) => setSlippage(e.target.value)}
              />
            </>
          ) : (
            address.length >= 32 && (
              <div className="sm:col-span-2">
                <QueryMessage error={error} notFound="There is no Orca pool in this address." />
              </div>
            )
          )}
          {typeof range === 'string' && (
            <p role="alert" className="text-sm text-yellow-500 sm:col-span-2">{range}</p>
          )}
          <div className="flex gap-2 sm:col-span-2">
            <Button type="submit" disabled={!Array.isArray(range) || open.isPending}>
              {open.isPending ? 'Opening...' : 'Open'}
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

export function RebalanceForm({ position, onDone }: { position: Position; onDone: () => void }) {
  const [lower, setLower] = useState('')
  const [upper, setUpper] = useState('')
  const { data: pool, error } = usePool(position.pool_address)
  const rebalance = useAction(
    ([new_tick_lower, new_tick_upper]: [number, number]) =>
      rebalancePosition(position.address, { new_tick_lower, new_tick_upper }),
    { refresh: ['position', 'positions', 'operations'], onSuccess: onDone },
  )
  if (!pool) return <QueryMessage error={error} />

  const range = lower && upper ? rangeOf(lower, upper, pool) : undefined
  return (
    <form
      className="grid w-full gap-4 sm:grid-cols-2"
      onSubmit={(event) => {
        event.preventDefault()
        if (Array.isArray(range)) rebalance.mutate(range)
      }}
    >
      <RangeFields pool={pool} lower={lower} upper={upper} onLower={setLower} onUpper={setUpper} />
      {typeof range === 'string' && (
        <p role="alert" className="text-sm text-yellow-500 sm:col-span-2">{range}</p>
      )}
      <div className="flex gap-2 sm:col-span-2">
        <Button type="submit" disabled={!Array.isArray(range) || rebalance.isPending}>
          {rebalance.isPending ? 'Rebalancing...' : 'Move the range'}
        </Button>
        <Button type="button" variant="outline" onClick={onDone}>
          Cancel
        </Button>
      </div>
    </form>
  )
}

export function IncreaseForm({ position, onDone }: { position: Position; onDone: () => void }) {
  const [amountA, setAmountA] = useState('')
  const [amountB, setAmountB] = useState('')
  const [operationId] = useState(newId)
  const { data: pool, error } = usePool(position.pool_address)
  const increase = useAction(
    (pool: Pool) =>
      increasePosition(position.address, {
        amount_a: toBaseUnits(Number(amountA), pool.token_a.decimals),
        amount_b: toBaseUnits(Number(amountB), pool.token_b.decimals),
        operation_id: operationId,
      }),
    { refresh: ['position', 'positions', 'operations'], onSuccess: onDone },
  )
  if (!pool) return <QueryMessage error={error} />

  return (
    <form
      className="grid w-full gap-4 sm:grid-cols-2"
      onSubmit={(event) => {
        event.preventDefault()
        increase.mutate(pool)
      }}
    >
      <p className="text-sm text-muted-foreground sm:col-span-2">
        Both tokens are needed while the position is in range. What does not fit stays in the wallet.
      </p>
      <AmountFields pool={pool} a={amountA} b={amountB} onA={setAmountA} onB={setAmountB} />
      <FormButtons label="Add liquidity" pending={increase.isPending} onCancel={onDone} />
    </form>
  )
}

export function DecreaseForm({ position, onDone }: { position: Position; onDone: () => void }) {
  const [percent, setPercent] = useState('50')
  const [operationId] = useState(newId)
  const decrease = useAction(
    () => decreasePosition(position.address, { liquidity_pct: percent, operation_id: operationId }),
    { refresh: ['position', 'positions', 'operations'], onSuccess: onDone },
  )
  return (
    <form
      className="grid w-full gap-4 sm:grid-cols-2"
      onSubmit={(event) => {
        event.preventDefault()
        decrease.mutate(undefined)
      }}
    >
      <InputField
        label="Liquidity to remove (%)"
        type="number"
        min={0.01}
        max={100}
        step={0.01}
        required
        value={percent}
        onChange={(e) => setPercent(e.target.value)}
      />
      <FormButtons label="Remove liquidity" pending={decrease.isPending} onCancel={onDone} />
    </form>
  )
}

function FormButtons({
  label,
  pending,
  onCancel,
}: {
  label: string
  pending: boolean
  onCancel: () => void
}) {
  return (
    <div className="flex gap-2 sm:col-span-2">
      <Button type="submit" disabled={pending}>
        {pending ? 'Sending...' : label}
      </Button>
      <Button type="button" variant="outline" onClick={onCancel}>
        Cancel
      </Button>
    </div>
  )
}
