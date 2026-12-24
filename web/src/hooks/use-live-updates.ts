import { useEffect, useSyncExternalStore } from 'react'
import { useQueryClient } from '@tanstack/react-query'
import type { Position } from '@/lib/api'
import { toast } from '@/hooks/use-toast'
import { alertsWs, connectWebSockets, disconnectWebSockets, positionsWs } from '@/lib/websocket'

/** Keeps the queries up to date with the WebSocket events. Returns whether it is connected. */
export function useLiveUpdates(): boolean {
  const queryClient = useQueryClient()

  useEffect(() => {
    const stopPositions = positionsWs.subscribe((update) => {
      if (update.update_type === 'position_update') {
        const position = update.data as Position
        queryClient.setQueryData(['position', position.address], position)
      } else if (update.update_type === 'position_removed') {
        queryClient.removeQueries({ queryKey: ['position', update.position_address] })
      } else {
        queryClient.invalidateQueries({ queryKey: ['operations'] })
        return
      }
      queryClient.invalidateQueries({ queryKey: ['positions'] })
      queryClient.invalidateQueries({ queryKey: ['portfolio-analytics'] })
    })
    const stopAlerts = alertsWs.subscribe((alert) => {
      toast({
        title: alert.level === 'info' ? undefined : `${alert.level} alert`,
        description: alert.message,
        variant: alert.level === 'critical' ? 'destructive' : 'default',
      })
    })
    connectWebSockets()

    return () => {
      stopPositions()
      stopAlerts()
      disconnectWebSockets()
    }
  }, [queryClient])

  const positions = useSyncExternalStore(positionsWs.onStatus, positionsWs.isOpen)
  const alerts = useSyncExternalStore(alertsWs.onStatus, alertsWs.isOpen)
  return positions && alerts
}
