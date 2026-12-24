import { useState } from 'react'
import { useQuery } from '@tanstack/react-query'
import { Link, useSearchParams } from 'react-router'
import { Plus, Play, Square, RefreshCw } from 'lucide-react'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { Button } from '@/components/ui/button'
import { QueryMessage } from '@/components/QueryMessage'
import { StrategyForm } from '@/components/StrategyForm'
import { useAction } from '@/hooks/use-action'
import { STRATEGY_TYPES } from '@/lib/strategies'
import { getStrategies, startStrategy, stopStrategy } from '@/lib/api'

export default function Strategies() {
  const pool = useSearchParams()[0].get('pool') ?? ''
  const [creating, setCreating] = useState(pool !== '')
  const { data, error, refetch } = useQuery({
    queryKey: ['strategies'],
    queryFn: getStrategies,
  })

  const start = useAction(startStrategy, { refresh: ['strategies', 'strategy'] })
  const stop = useAction(stopStrategy, { refresh: ['strategies', 'strategy'] })

  const strategies = data?.strategies || []

  return (
    <div className="space-y-6">
      <div className="flex items-center justify-between">
        <h1 className="text-3xl font-bold">Strategies</h1>
        <div className="flex gap-2">
          <Button variant="outline" size="sm" onClick={() => refetch()}>
            <RefreshCw className="h-4 w-4 mr-2" />
            Refresh
          </Button>
          <Button size="sm" onClick={() => setCreating(true)}>
            <Plus className="h-4 w-4 mr-2" />
            Create Strategy
          </Button>
        </div>
      </div>

      {creating && <StrategyForm initialPool={pool} onDone={() => setCreating(false)} />}

      {!data ? (
        <QueryMessage error={error} />
      ) : strategies.length === 0 ? (
        <Card>
          <CardContent className="py-8 text-center text-muted-foreground">
            No strategies found. Create your first strategy to automate your LP positions.
          </CardContent>
        </Card>
      ) : (
        <div className="grid gap-4 md:grid-cols-2 lg:grid-cols-3">
          {strategies.map((strategy) => (
            <Card key={strategy.id}>
              <CardHeader className="flex flex-row items-center justify-between space-y-0 pb-2">
                <CardTitle className="text-lg">{strategy.name}</CardTitle>
                <span className={`px-2 py-1 rounded-full text-xs font-medium ${
                  strategy.running 
                    ? 'bg-green-500/10 text-green-500' 
                    : 'bg-muted text-muted-foreground'
                }`}>
                  {strategy.running ? 'Running' : 'Stopped'}
                </span>
              </CardHeader>
              <CardContent className="space-y-4">
                <div className="text-sm text-muted-foreground">
                  {strategy.description || 'No description'}
                </div>
                <div className="flex items-center gap-2 text-sm">
                  <span className="text-muted-foreground">Type:</span>
                  <span>{STRATEGY_TYPES[strategy.strategy_type].name}</span>
                </div>
                <div className="flex gap-2">
                  <Button variant="outline" size="sm" className="flex-1" asChild>
                    <Link to={`/strategies/${strategy.id}`}>View Details</Link>
                  </Button>
                  {strategy.running ? (
                    <Button 
                      variant="destructive"
                      aria-label="Stop"
                      size="sm"
                      onClick={() => stop.mutate(strategy.id)}
                      disabled={stop.isPending}
                    >
                      <Square className="h-4 w-4" />
                    </Button>
                  ) : (
                    <Button 
                      variant="default"
                      aria-label="Start"
                      size="sm"
                      onClick={() => start.mutate(strategy.id)}
                      disabled={start.isPending}
                    >
                      <Play className="h-4 w-4" />
                    </Button>
                  )}
                </div>
              </CardContent>
            </Card>
          ))}
        </div>
      )}
    </div>
  )
}
