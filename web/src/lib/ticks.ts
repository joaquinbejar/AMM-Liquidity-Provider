// Conversions between the prices that people use and the ticks of a pool

import type { Pool } from './api'

type Scale = Pick<Pool, 'token_a' | 'token_b'>

const scale = (pool: Scale) => 10 ** (pool.token_a.decimals - pool.token_b.decimals)

export const tickToPrice = (tick: number, pool: Scale) => 1.0001 ** tick * scale(pool)

/** The nearest tick to a price that a position of the pool can use. */
export function priceToTick(price: number, pool: Scale & Pick<Pool, 'tick_spacing'>): number {
  const tick = Math.log(price / scale(pool)) / Math.log(1.0001)
  return Math.round(tick / pool.tick_spacing) * pool.tick_spacing
}

/** An amount in the smallest unit of a token, that is what the API expects. */
export const toBaseUnits = (amount: number, decimals: number) =>
  Math.round(amount * 10 ** decimals)
