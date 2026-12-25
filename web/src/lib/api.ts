// API client for CLMM LP backend

import { getApiKey } from './auth'
import type { components } from './schema'

// Generated from the OpenAPI specification: `npm run api-types` updates them
type Schemas = components['schemas']
export type Decision = Schemas['DecisionResponse']
export type HealthResponse = Schemas['HealthResponse']
export type Message = Schemas['MessageResponse']
export type ActionResult = Schemas['ActionResponse']
export type DecreaseRequest = Schemas['RepeatableDecreaseRequest']
export type IncreaseRequest = Schemas['IncreaseRequest']
export type OpenPositionRequest = Schemas['OpenPositionRequest']
export type Operation = Schemas['OperationResponse']
export type Pool = Schemas['PoolResponse']
export type PoolHour = Schemas['PoolHour']
export type Position = Schemas['PositionResponse']
export type RebalanceRequest = Schemas['RebalanceRequest']
export type Strategy = Schemas['StrategyResponse']
export type StrategyRequest = Schemas['CreateStrategyRequest']
export type StrategyType = Schemas['StrategyType']

const API_BASE = '/api/v1'

export class ApiError extends Error {
  readonly status: number

  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

async function fetchJson<T>(url: string, method = 'GET', body?: unknown): Promise<T> {
  const apiKey = getApiKey()
  const response = await fetch(`${API_BASE}${url}`, {
    method,
    headers: {
      ...(body !== undefined && { 'Content-Type': 'application/json' }),
      ...(apiKey && { 'X-API-Key': apiKey }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  })

  if (!response.ok) {
    // Proxies and the rate limiter do not answer with JSON
    const error: Partial<Schemas['ErrorResponse']> = await response.json().catch(() => ({}))
    throw new ApiError(response.status, error.message ?? `HTTP ${response.status}`)
  }
  return response.json()
}

const path = encodeURIComponent

// Health
export const getHealth = () => fetchJson<HealthResponse>('/health')

// Positions
export const getPositions = () => fetchJson<Schemas['ListPositionsResponse']>('/positions')
export const getPosition = (address: string) =>
  fetchJson<Position>(`/positions/${path(address)}`)
export const openPosition = (data: OpenPositionRequest) =>
  fetchJson<ActionResult>('/positions', 'POST', data)
export const closePosition = (address: string) =>
  fetchJson<ActionResult>(`/positions/${path(address)}`, 'DELETE')
export const collectFees = (address: string) =>
  fetchJson<ActionResult>(`/positions/${path(address)}/collect`, 'POST')
export const rebalancePosition = (address: string, data: RebalanceRequest) =>
  fetchJson<ActionResult>(`/positions/${path(address)}/rebalance`, 'POST', data)
export const increasePosition = (address: string, data: IncreaseRequest) =>
  fetchJson<ActionResult>(`/positions/${path(address)}/increase`, 'POST', data)
export const decreasePosition = (address: string, data: DecreaseRequest) =>
  fetchJson<ActionResult>(`/positions/${path(address)}/decrease`, 'POST', data)
export const closeAllPositions = () =>
  fetchJson<Schemas['CloseAllResponse']>('/positions/close-all', 'POST')

// Operations
export const getOperations = () => fetchJson<Schemas['ListOperationsResponse']>('/operations')
export const retryOperation = (id: string) =>
  fetchJson<ActionResult>(`/operations/${path(id)}/retry`, 'POST')

// Strategies
export const getStrategies = () => fetchJson<Schemas['ListStrategiesResponse']>('/strategies')
export const getStrategy = (id: string) => fetchJson<Strategy>(`/strategies/${path(id)}`)
export const getStrategyPerformance = (id: string) =>
  fetchJson<Schemas['StrategyPerformanceResponse']>(`/strategies/${path(id)}/performance`)
export const getStrategyResults = (id: string) =>
  fetchJson<Schemas['StrategyResultsResponse']>(`/strategies/${path(id)}/results`)
export const getStrategyDecisions = (id: string) =>
  fetchJson<Schemas['ListDecisionsResponse']>(`/strategies/${path(id)}/decisions`)
export const createStrategy = (data: StrategyRequest) =>
  fetchJson<Strategy>('/strategies', 'POST', data)
export const deleteStrategy = (id: string) =>
  fetchJson<Message>(`/strategies/${path(id)}`, 'DELETE')
export const startStrategy = (id: string) =>
  fetchJson<Message>(`/strategies/${path(id)}/start`, 'POST')
export const stopStrategy = (id: string) =>
  fetchJson<Message>(`/strategies/${path(id)}/stop`, 'POST')

// Pools
export const getPools = () => fetchJson<Schemas['ListPoolsResponse']>('/pools')
export const getPool = (address: string) => fetchJson<Pool>(`/pools/${path(address)}`)
export const getPoolHistory = (address: string, days: number) =>
  fetchJson<Schemas['PoolHistoryResponse']>(`/pools/${path(address)}/history?days=${days}`)

// Analytics
export const getPortfolioAnalytics = () =>
  fetchJson<Schemas['PortfolioAnalyticsResponse']>('/analytics/portfolio')
