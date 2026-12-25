// WebSocket client for real-time updates

import { getApiKey, isValidKey } from './auth'
import type { Operation, Position } from './api'

export type PositionUpdate = {
  position_address: string
  timestamp: string
} & (
  | { update_type: 'position_update'; data: Position }
  | { update_type: 'position_removed'; data: null }
  | { update_type: 'operation_update'; data: Operation }
)

export interface AlertUpdate {
  level: 'info' | 'warning' | 'critical'
  message: string
  timestamp: string
  position_address: string | null
}

const MAX_DELAY_MS = 30_000

class WebSocketClient<T> {
  private readonly endpoint: string
  private ws: WebSocket | null = null
  private handlers = new Set<(message: T) => void>()
  private listeners = new Set<() => void>()
  private attempts = 0
  private timer?: ReturnType<typeof setTimeout>

  constructor(endpoint: string) {
    this.endpoint = endpoint
  }

  connect() {
    this.disconnect()

    const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
    // Browsers cannot set headers here, so the key travels as a subprotocol
    const apiKey = getApiKey()
    // The constructor would throw. The Settings page explains it
    if (!isValidKey(apiKey)) return
    const protocols = apiKey ? ['clmm.v1', `clmm.auth.${apiKey}`] : ['clmm.v1']
    const ws = new WebSocket(`${protocol}//${window.location.host}${this.endpoint}`, protocols)
    this.ws = ws

    ws.onopen = () => {
      this.attempts = 0
      this.notify()
    }
    ws.onmessage = (event) => {
      let message: T
      try {
        message = JSON.parse(event.data)
      } catch (error) {
        console.error('Failed to parse WebSocket message:', error)
        return
      }
      this.handlers.forEach((handler) => handler(message))
    }
    ws.onclose = () => {
      // Do not reconnect a socket that was closed or replaced on purpose
      if (this.ws !== ws) return
      this.notify()
      const delay = Math.min(1000 * 2 ** this.attempts, MAX_DELAY_MS)
      this.attempts++
      this.timer = setTimeout(() => this.open(), delay)
    }
  }

  /** Connects again, keeping the count of attempts. */
  private open() {
    const attempts = this.attempts
    this.connect()
    this.attempts = attempts
  }

  disconnect() {
    clearTimeout(this.timer)
    this.attempts = 0
    const ws = this.ws
    this.ws = null
    ws?.close()
    this.notify()
  }

  isOpen = () => this.ws?.readyState === WebSocket.OPEN

  /** Calls the handler with every message. Returns how to stop. */
  subscribe(handler: (message: T) => void) {
    this.handlers.add(handler)
    return () => {
      this.handlers.delete(handler)
    }
  }

  /** Calls the listener when the connection opens or closes. */
  onStatus = (listener: () => void) => {
    this.listeners.add(listener)
    return () => {
      this.listeners.delete(listener)
    }
  }

  private notify() {
    this.listeners.forEach((listener) => listener())
  }
}

export const positionsWs = new WebSocketClient<PositionUpdate>('/api/v1/ws/positions')
export const alertsWs = new WebSocketClient<AlertUpdate>('/api/v1/ws/alerts')

export function connectWebSockets() {
  positionsWs.connect()
  alertsWs.connect()
}

export function disconnectWebSockets() {
  positionsWs.disconnect()
  alertsWs.disconnect()
}
