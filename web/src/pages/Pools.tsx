import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router'
import { RefreshCw } from 'lucide-react'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { QueryMessage } from '@/components/QueryMessage'
import { getPools } from '@/lib/api'
import { formatUSD, formatPercent, pairName, shortenAddress } from '@/lib/utils'

export default function Pools() {
  const { data, error, refetch } = useQuery({
    queryKey: ['pools'],
    queryFn: getPools,
  })

  const pools = data?.pools || []

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <h1 className="text-3xl font-bold">Pools</h1>
        <Button variant="outline" size="sm" onClick={() => refetch()}>
          <RefreshCw className="h-4 w-4 mr-2" />
          Refresh
        </Button>
      </div>

      <Card>
        <CardHeader>
          <CardTitle>Most traded Orca pools</CardTitle>
        </CardHeader>
        <CardContent>
          {!data ? (
            <QueryMessage error={error} />
          ) : pools.length === 0 ? (
            <div className="text-center py-8 text-muted-foreground">
              No pools found.
            </div>
          ) : (
            <div className="overflow-x-auto">
              <table className="w-full">
                <thead>
                  <tr className="border-b text-left text-sm text-muted-foreground">
                    <th className="pb-3 font-medium">Pool</th>
                    <th className="pb-3 font-medium">Pair</th>
                    <th className="pb-3 font-medium text-right">TVL</th>
                    <th className="pb-3 font-medium text-right">24h Volume</th>
                    <th className="pb-3 font-medium text-right">Fee APR (24h)</th>
                  </tr>
                </thead>
                <tbody>
                  {pools.map((pool) => (
                    <tr key={pool.address} className="border-b last:border-0">
                      <td className="py-4">
                        <Link 
                          to={`/pools/${pool.address}`}
                          className="font-mono text-sm hover:text-primary"
                        >
                          {shortenAddress(pool.address)}
                        </Link>
                      </td>
                      <td className="py-4">
                        <span className="font-medium">
                          {pairName(pool)}
                        </span>
                        <span className="ml-2 text-xs text-muted-foreground">
                          {Number(pool.fee_rate_bps) / 100}%
                        </span>
                      </td>
                      <td className="py-4 text-right">{pool.tvl_usd ? formatUSD(pool.tvl_usd) : 'N/A'}</td>
                      <td className="py-4 text-right">{pool.volume_24h_usd ? formatUSD(pool.volume_24h_usd) : 'N/A'}</td>
                      <td className="py-4 text-right text-green-500">
                        {pool.fee_apr_pct ? formatPercent(pool.fee_apr_pct) : 'N/A'}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </CardContent>
      </Card>
    </div>
  )
}
