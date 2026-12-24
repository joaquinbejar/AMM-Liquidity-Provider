import { useState } from 'react'
import { keepPreviousData, useQuery } from '@tanstack/react-query'
import { useParams, Link } from 'react-router'
import { ArrowLeft } from 'lucide-react'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { PriceChart } from '@/components/PriceChart'
import { QueryMessage, Row } from '@/components/QueryMessage'
import { getPool, getPoolHistory } from '@/lib/api'
import { formatPercent, formatPrice, formatUSD, pairName, shortenAddress } from '@/lib/utils'

const PERIODS = [1, 7, 30, 90]

function History({ address }: { address: string }) {
  const [days, setDays] = useState(7)
  const { data, error, isPlaceholderData } = useQuery({
    queryKey: ['pool-history', address, days],
    queryFn: () => getPoolHistory(address, days),
    placeholderData: keepPreviousData,
    staleTime: 5 * 60 * 1000,
  })

  return (
    <Card>
      <CardHeader className="space-y-4">
        <CardTitle>{data ? `${data.symbol_a} price in ${data.symbol_b}` : 'Price'}</CardTitle>
        <div className="flex gap-2" role="group" aria-label="Period">
          {PERIODS.map((period) => (
            <Button
              key={period}
              size="sm"
              variant={period === days ? 'secondary' : 'ghost'}
              aria-pressed={period === days}
              onClick={() => setDays(period)}
            >
              {period === 1 ? '24h' : `${period}d`}
            </Button>
          ))}
        </div>
      </CardHeader>
      <CardContent className={isPlaceholderData ? 'opacity-50' : ''}>
        {!data ? (
          <QueryMessage error={error} notFound="There is no history of this pool." />
        ) : data.hours.length < 2 ? (
          <p className="py-8 text-center text-muted-foreground">Nobody traded in this period.</p>
        ) : (
          <PriceChart hours={data.hours} unit={data.symbol_b} />
        )}
      </CardContent>
    </Card>
  )
}

export default function PoolDetail() {
  const { address = '' } = useParams<{ address: string }>()
  const { data: pool, error } = useQuery({
    queryKey: ['pool', address],
    queryFn: () => getPool(address),
    refetchInterval: 15000,
  })

  if (!pool) {
    return <QueryMessage error={error} notFound="Pool not found" />
  }

  return (
    <div className="space-y-6">
      <div className="flex flex-wrap items-center gap-4">
        <Button variant="ghost" size="icon" asChild>
          <Link to="/pools" aria-label="Back to pools">
            <ArrowLeft className="h-4 w-4" />
          </Link>
        </Button>
        <h1 className="text-3xl font-bold">{pairName(pool)}</h1>
        <span className="text-muted-foreground">{Number(pool.fee_rate_bps) / 100}% fee</span>
        <div className="flex-1" />
        <Button size="sm" variant="outline" asChild>
          <Link to={`/strategies?pool=${pool.address}`}>Create Strategy</Link>
        </Button>
        <Button size="sm" asChild>
          <Link to={`/positions?pool=${pool.address}`}>Open Position</Link>
        </Button>
      </div>

      <History address={address} />

      <div className="grid gap-6 md:grid-cols-2 lg:grid-cols-3">
        <Card>
          <CardHeader>
            <CardTitle>Activity</CardTitle>
          </CardHeader>
          <CardContent className="space-y-4">
            <Row label="TVL">{pool.tvl_usd ? formatUSD(pool.tvl_usd) : 'N/A'}</Row>
            <Row label="24h Volume">
              {pool.volume_24h_usd ? formatUSD(pool.volume_24h_usd) : 'N/A'}
            </Row>
            <Row label="Fee APR (24h)">
              {pool.fee_apr_pct ? formatPercent(pool.fee_apr_pct) : 'N/A'}
            </Row>
            <p className="text-xs text-muted-foreground">
              The APR is the mean of the whole pool, not what a position would earn.
            </p>
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle>State</CardTitle>
          </CardHeader>
          <CardContent className="space-y-4">
            <Row label="Price">{formatPrice(pool.price)}</Row>
            <Row label="Tick">{pool.current_tick}</Row>
            <Row label="Tick Spacing">{pool.tick_spacing}</Row>
            <Row label="Liquidity">{pool.liquidity}</Row>
          </CardContent>
        </Card>

        <Card>
          <CardHeader>
            <CardTitle>Addresses</CardTitle>
          </CardHeader>
          <CardContent className="space-y-4 font-mono text-sm">
            <Row label="Pool">{shortenAddress(pool.address, 8)}</Row>
            <Row label={pool.token_a.symbol ?? 'Token A'}>
              {shortenAddress(pool.token_a.mint, 8)}
            </Row>
            <Row label={pool.token_b.symbol ?? 'Token B'}>
              {shortenAddress(pool.token_b.mint, 8)}
            </Row>
          </CardContent>
        </Card>
      </div>
    </div>
  )
}
