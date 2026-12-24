import { useQuery } from '@tanstack/react-query'
import { Link } from 'react-router'
import { 
  TrendingUp, 
  TrendingDown, 
  DollarSign, 
  Activity,
  AlertTriangle,
  ArrowRight
} from 'lucide-react'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { QueryMessage } from '@/components/QueryMessage'
import { getPortfolioAnalytics, getPositions, getHealth } from '@/lib/api'
import { formatUSD, formatPercent } from '@/lib/utils'

export default function Dashboard() {
  const { data: analytics } = useQuery({
    queryKey: ['portfolio-analytics'],
    queryFn: getPortfolioAnalytics,
    refetchInterval: 30000,
  })

  const { data: positionsData, error: positionsError } = useQuery({
    queryKey: ['positions'],
    queryFn: getPositions,
    refetchInterval: 30000,
  })

  const { data: health, error: healthError } = useQuery({
    queryKey: ['health'],
    queryFn: getHealth,
    refetchInterval: 30000,
  })

  const positions = positionsData?.positions || []
  const activePositions = positions.filter(p => p.status === 'active' || p.status === 'out_of_range')

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <h1 className="text-3xl font-bold">Dashboard</h1>
        <div className="flex items-center gap-2">
          <div className={`h-2 w-2 rounded-full ${health?.status === 'healthy' ? 'bg-green-500' : 'bg-yellow-500'}`} />
          <span className="text-sm text-muted-foreground">
            {health?.status ?? (healthError ? 'unreachable' : 'Checking...')}
          </span>
        </div>
      </div>

      {/* Stats Grid */}
      <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-4">
        <Card>
          <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-2">
            <CardTitle className="text-sm font-medium">Total Value</CardTitle>
            <DollarSign className="h-4 w-4 text-muted-foreground" />
          </CardHeader>
          <CardContent>
            <div className="text-2xl font-bold">
              {!analytics ? '...' : formatUSD(analytics?.total_value_usd || '0')}
            </div>
            <p className="text-xs text-muted-foreground">
              {analytics?.active_positions || 0} active positions
              {analytics?.unvalued_positions ? `, ${analytics.unvalued_positions} without price` : ''}
            </p>
          </CardContent>
        </Card>

        <Card>
          <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-2">
            <CardTitle className="text-sm font-medium">Total PnL</CardTitle>
            {parseFloat(analytics?.total_pnl_pct || '0') >= 0 ? (
              <TrendingUp className="h-4 w-4 text-green-500" />
            ) : (
              <TrendingDown className="h-4 w-4 text-red-500" />
            )}
          </CardHeader>
          <CardContent>
            <div className={`text-2xl font-bold ${
              parseFloat(analytics?.total_pnl_pct || '0') >= 0 ? 'text-green-500' : 'text-red-500'
            }`}>
              {!analytics ? '...' : formatPercent(analytics?.total_pnl_pct || '0')}
            </div>
            <p className="text-xs text-muted-foreground">
              {formatUSD(analytics?.total_pnl_usd || '0')}
            </p>
          </CardContent>
        </Card>

        <Card>
          <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-2">
            <CardTitle className="text-sm font-medium">Fees Earned</CardTitle>
            <Activity className="h-4 w-4 text-muted-foreground" />
          </CardHeader>
          <CardContent>
            <div className="text-2xl font-bold text-green-500">
              {!analytics ? '...' : formatUSD(analytics?.total_fees_usd || '0')}
            </div>
            <p className="text-xs text-muted-foreground">
              Since tracking started
            </p>
          </CardContent>
        </Card>

        <Card>
          <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-2">
            <CardTitle className="text-sm font-medium">Impermanent Loss</CardTitle>
            <AlertTriangle className="h-4 w-4 text-yellow-500" />
          </CardHeader>
          <CardContent>
            <div className="text-2xl font-bold text-yellow-500">
              {!analytics ? '...' : formatPercent(analytics?.total_il_pct || '0')}
            </div>
            <p className="text-xs text-muted-foreground">
              Average per position
            </p>
          </CardContent>
        </Card>
      </div>

      {/* Active Positions */}
      <Card>
        <CardHeader className="flex flex-row items-center justify-between">
          <CardTitle>Active Positions</CardTitle>
          <Button variant="ghost" size="sm" asChild>
            <Link to="/positions">
              View All <ArrowRight className="ml-2 h-4 w-4" />
            </Link>
          </Button>
        </CardHeader>
        <CardContent>
          {!positionsData ? (
            <QueryMessage error={positionsError} />
          ) : activePositions.length === 0 ? (
            <div className="text-center py-8 text-muted-foreground">
              No active positions
            </div>
          ) : (
            <div className="space-y-4">
              {activePositions.slice(0, 5).map((position) => (
                <Link 
                  key={position.address}
                  to={`/positions/${position.address}`}
                  className="flex items-center justify-between p-4 rounded-lg border hover:bg-accent transition-colors"
                >
                  <div>
                    <div className="font-medium">
                      {position.pool_address.slice(0, 8)}...
                    </div>
                    <div className="text-sm text-muted-foreground">
                      Tick: {position.tick_lower} → {position.tick_upper}
                    </div>
                  </div>
                  <div className="text-right">
                    <div className="font-medium">
                      {position.value_usd ? formatUSD(position.value_usd) : 'No price'}
                    </div>
                    {position.pnl && (
                      <div className={`text-sm ${
                        parseFloat(position.pnl.net_pnl_pct) >= 0 ? 'text-green-500' : 'text-red-500'
                      }`}>
                        {formatPercent(position.pnl.net_pnl_pct)}
                      </div>
                    )}
                  </div>
                  <div className={`h-2 w-2 rounded-full ${position.in_range ? 'bg-green-500' : 'bg-yellow-500'}`} />
                </Link>
              ))}
            </div>
          )}
        </CardContent>
      </Card>
    </div>
  )
}
