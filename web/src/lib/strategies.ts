import type { StrategyType } from './api'

export const STRATEGY_TYPES: Record<StrategyType, { name: string; description: string }> = {
  static_range: { name: 'Static', description: 'Never moves the range' },
  periodic: { name: 'Periodic', description: 'Moves the range at fixed intervals' },
  threshold: {
    name: 'Threshold',
    description: 'Moves the range when the price leaves it or gets far from its center',
  },
  il_limit: {
    name: 'IL limit',
    description: 'Moves the range when the price leaves it or the impermanent loss is too high',
  },
}
