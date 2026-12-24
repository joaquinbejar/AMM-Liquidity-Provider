import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react'
import type { PoolHour } from '@/lib/api'
import { formatCompact, formatDate, formatPrice } from '@/lib/utils'

const HEIGHT = 260
const MARGIN = { top: 12, right: 72, bottom: 28, left: 64 }
const DAY_MS = 24 * 60 * 60 * 1000

/** Round values that cover a range, and the decimals they need. */
function ticksOf(min: number, max: number) {
  const rough = (max - min) / 4 || Math.abs(max) / 10 || 1
  const power = 10 ** Math.floor(Math.log10(rough))
  const step = [1, 2, 5, 10].map((n) => n * power).find((s) => s >= rough) ?? rough
  const first = Math.floor(min / step)
  const last = Math.ceil(max / step)
  return {
    values: Array.from({ length: last - first + 1 }, (_, i) => (first + i) * step),
    decimals: Math.min(12, Math.max(0, -Math.floor(Math.log10(step)))),
  }
}

/** Hourly price of a pool. */
export function PriceChart({ hours, unit }: { hours: PoolHour[]; unit: string }) {
  const container = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(0)
  const [selected, setSelected] = useState<number | null>(null)

  useEffect(() => {
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width))
    if (container.current) observer.observe(container.current)
    return () => observer.disconnect()
  }, [])

  const points = hours.map((h) => ({
    time: Date.parse(h.time),
    price: Number(h.price),
    volume: h.volume,
  }))
  const prices = points.map((p) => p.price)
  const { values, decimals } = ticksOf(Math.min(...prices), Math.max(...prices))
  const [low, high] = [values[0], values[values.length - 1]]
  const [start, end] = [points[0].time, points[points.length - 1].time]

  const right = Math.max(width - MARGIN.right, MARGIN.left + 1)
  const bottom = HEIGHT - MARGIN.bottom
  const x = (time: number) =>
    MARGIN.left + ((time - start) / (end - start || 1)) * (right - MARGIN.left)
  const y = (price: number) =>
    bottom - ((price - low) / (high - low || 1)) * (bottom - MARGIN.top)

  const days = (end - start) / DAY_MS
  const gaps = width < 480 ? 2 : 4
  const timeTicks = Array.from({ length: gaps + 1 }, (_, i) => start + ((end - start) * i) / gaps)
  const timeLabel = (time: number) =>
    new Date(time).toLocaleString(
      'en-US',
      days <= 2 ? { hour: '2-digit', minute: '2-digit' } : { month: 'short', day: 'numeric' },
    )

  // The number of points can change while one is selected
  const index = selected === null ? null : Math.min(selected, points.length - 1)
  const point = index === null ? null : points[index]
  const last = points[points.length - 1]

  const select = (event: PointerEvent<SVGSVGElement>) => {
    const offset = event.clientX - event.currentTarget.getBoundingClientRect().left
    const time = start + ((offset - MARGIN.left) / (right - MARGIN.left)) * (end - start)
    const next = points.findIndex((p) => p.time >= time)
    const after = next === -1 ? points.length - 1 : next
    const before = Math.max(after - 1, 0)
    setSelected(time - points[before].time < points[after].time - time ? before : after)
  }
  const move = (event: KeyboardEvent) => {
    const steps: Record<string, number> = { ArrowLeft: -1, ArrowRight: 1 }
    const step = steps[event.key]
    if (!step) return
    event.preventDefault()
    setSelected(Math.min(Math.max((index ?? points.length - 1) + step, 0), points.length - 1))
  }

  return (
    <div>
      <div ref={container} className="relative" style={{ height: HEIGHT }}>
        {width > 0 && (
          <svg
            width={width}
            height={HEIGHT}
            role="img"
            aria-label={`Price in ${unit}: from ${formatPrice(points[0].price)} to ${formatPrice(last.price)}. Use the arrow keys to read each hour.`}
            tabIndex={0}
            className="touch-pan-y"
            onPointerMove={select}
            onPointerLeave={() => setSelected(null)}
            onFocus={() => setSelected(points.length - 1)}
            onBlur={() => setSelected(null)}
            onKeyDown={move}
          >
            {values.map((value) => (
              <g key={value}>
                <line x1={MARGIN.left} x2={right} y1={y(value)} y2={y(value)} stroke="var(--chart-grid)" />
                <text
                  x={MARGIN.left - 8}
                  y={y(value)}
                  dy="0.32em"
                  textAnchor="end"
                  className="fill-muted-foreground text-xs tabular-nums"
                >
                  {value.toLocaleString('en-US', {
                    minimumFractionDigits: decimals,
                    maximumFractionDigits: decimals,
                  })}
                </text>
              </g>
            ))}
            {timeTicks.map((time, i) => (
              <text
                key={i}
                x={x(time)}
                y={HEIGHT - 8}
                textAnchor="middle"
                className="fill-muted-foreground text-xs tabular-nums"
              >
                {timeLabel(time)}
              </text>
            ))}
            {point && (
              <line
                x1={x(point.time)}
                x2={x(point.time)}
                y1={MARGIN.top}
                y2={bottom}
                stroke="var(--chart-axis)"
              />
            )}
            <polyline
              points={points.map((p) => `${x(p.time)},${y(p.price)}`).join(' ')}
              fill="none"
              stroke="var(--chart-series)"
              strokeWidth={2}
              strokeLinejoin="round"
              strokeLinecap="round"
            />
            <circle
              cx={x((point ?? last).time)}
              cy={y((point ?? last).price)}
              r={5}
              fill="var(--chart-series)"
              stroke="hsl(var(--card))"
              strokeWidth={2}
            />
            <text
              x={right + 10}
              y={y(last.price)}
              dy="0.32em"
              className="fill-foreground text-xs font-semibold"
            >
              {formatPrice(last.price)}
            </text>
          </svg>
        )}
        {point && (
          <div
            className="pointer-events-none absolute top-0 whitespace-nowrap rounded-md border bg-popover px-3 py-2 text-xs shadow-lg"
            style={
              x(point.time) > width / 2
                ? { right: width - x(point.time) + 12 }
                : { left: x(point.time) + 12 }
            }
          >
            <div className="text-sm font-semibold">
              {formatPrice(point.price)} {unit}
            </div>
            <div className="text-muted-foreground">Volume {formatCompact(point.volume)} {unit}</div>
            <div className="text-muted-foreground">{formatDate(new Date(point.time))}</div>
          </div>
        )}
      </div>

      <details className="mt-4 text-sm">
        <summary className="cursor-pointer text-muted-foreground">Show as a table</summary>
        <div className="mt-2 max-h-64 overflow-auto">
          <table className="w-full tabular-nums">
            <thead>
              <tr className="border-b text-left text-muted-foreground">
                <th className="py-1 font-medium">Hour</th>
                <th className="py-1 text-right font-medium">Price ({unit})</th>
                <th className="py-1 text-right font-medium">Volume ({unit})</th>
              </tr>
            </thead>
            <tbody>
              {points.map((p) => (
                <tr key={p.time}>
                  <td className="py-1">{formatDate(new Date(p.time))}</td>
                  <td className="py-1 text-right">{formatPrice(p.price)}</td>
                  <td className="py-1 text-right">{formatCompact(p.volume)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </details>
    </div>
  )
}
