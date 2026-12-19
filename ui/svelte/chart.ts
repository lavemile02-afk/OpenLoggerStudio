// One uPlot panel per channel, stacked, with the unit on its axis. For a document
// the Rust side holds the data and sends only what the current window can show;
// during a download the samples are added as they arrive.
import { invoke } from '@tauri-apps/api/core'
import uPlot from 'uplot'
import 'uplot/dist/uPlot.min.css'
import type { ChannelInfo, DocumentInfo } from './bindings'

export type Chart = {
  zoom(factor: number): Promise<void>
  move(fraction: number): Promise<void>
  show(from: number, to: number): Promise<void>
  reset(): Promise<void>
  destroy(): void
}

export type LiveChart = {
  append(times: number[], values: (number | null)[][]): void
  destroy(): void
}

type Data = (number | null)[]

/** Height of the legend uPlot puts under a panel. */
const LEGEND = 36

function panels(
  element: HTMLElement,
  channels: ChannelInfo[],
  timeLabel: string,
  select: ((from: number, to: number) => void) | null,
) {
  const style = getComputedStyle(document.documentElement)
  const color = (name: string) => style.getPropertyValue(name).trim()
  const text = color('--dim')
  const grid = { stroke: color('--line'), width: 1 }
  const size = () => ({
    width: Math.max(300, element.clientWidth),
    height: Math.max(110, Math.floor(element.clientHeight / channels.length) - LEGEND),
  })

  const plots = channels.map((channel, index) => {
    const last = index === channels.length - 1
    const title = channel.unit ? `${channel.label} (${channel.unit})` : channel.label
    const options: uPlot.Options = {
      ...size(),
      // Times are already shifted to the zone of the file: show them as if UTC.
      tzDate: (seconds) => uPlot.tzDate(new Date(seconds * 1000), 'Etc/UTC'),
      series: [
        { label: timeLabel, value: '{YYYY}-{MM}-{DD} {HH}:{mm}:{ss}' },
        { label: title, stroke: color(`--series-${index % 4}`), width: 1.4 },
      ],
      axes: [
        // Only the lowest panel writes the dates.
        { stroke: text, grid, ticks: grid, ...(last ? {} : { size: 8, values: () => [] }) },
        { label: title, size: 62, stroke: text, grid, ticks: grid },
      ],
      cursor: { sync: { key: 'channels' }, drag: { x: select !== null, y: false, setScale: false } },
      hooks: {
        setSelect: [
          (plot) => {
            if (!select || plot.select.width < 4) return
            const from = plot.posToVal(plot.select.left, 'x')
            const to = plot.posToVal(plot.select.left + plot.select.width, 'x')
            plot.setSelect({ left: 0, top: 0, width: 0, height: 0 }, false)
            select(from, to)
          },
        ],
      },
    }
    return new uPlot(options, [[], []], element)
  })

  return {
    plots,
    resize: () => plots.forEach((plot) => plot.setSize(size())),
    destroy: () => plots.forEach((plot) => plot.destroy()),
  }
}

export function createChart(
  element: HTMLElement,
  info: DocumentInfo,
  timeLabel: string,
  onDrawn: (points: number) => void,
  onError: (error: unknown) => void,
): Chart {
  const view = panels(element, info.channels, timeLabel, (from, to) => {
    show(from, to).catch(onError)
  })
  const columns = info.channels.length + 1
  // A single time still needs a window around it.
  const first = info.start
  const last = info.end > info.start ? info.end : info.start + 1
  let from = first
  let to = last
  let asked = 0

  async function show(newFrom: number, newTo: number) {
    const span = Math.min(last - first, Math.max(1, newTo - newFrom))
    from = Math.min(Math.max(first, newFrom), last - span)
    to = from + span
    const request = ++asked
    const buffer = await invoke<ArrayBuffer>('view', {
      from,
      to,
      points: Math.round(view.plots[0]?.width ?? 1000),
    })
    // A later request has already been sent: this answer is stale.
    if (request !== asked) return
    const rows = buffer.byteLength / 8 / columns
    const data = Array.from({ length: columns }, (_, column) => {
      const values = new Float64Array(buffer, column * rows * 8, rows)
      return Array.from(values, (value) => (Number.isNaN(value) ? null : value))
    })
    view.plots.forEach((plot, index) =>
      plot.batch(() => {
        plot.setData([data[0], data[index + 1]] as never, false)
        plot.setScale('x', { min: from, max: to })
      }),
    )
    onDrawn(rows)
  }

  const observer = new ResizeObserver(() => {
    view.resize()
    show(from, to).catch(onError)
  })
  observer.observe(element)

  return {
    show,
    zoom: (factor) => {
      const middle = (from + to) / 2
      const half = ((to - from) * factor) / 2
      return show(middle - half, middle + half)
    },
    move: (fraction) => {
      const step = (to - from) * fraction
      return show(from + step, to + step)
    },
    reset: () => show(first, last),
    destroy: () => {
      observer.disconnect()
      asked++
      view.destroy()
    },
  }
}

export function createLiveChart(
  element: HTMLElement,
  channels: ChannelInfo[],
  timeLabel: string,
): LiveChart {
  const view = panels(element, channels, timeLabel, null)
  const times: number[] = []
  const columns: Data[] = channels.map(() => [])
  let frame = 0

  const observer = new ResizeObserver(() => view.resize())
  observer.observe(element)

  return {
    append(moreTimes, moreValues) {
      times.push(...moreTimes)
      columns.forEach((column, index) => column.push(...(moreValues[index] ?? [])))
      // Several messages may arrive between two frames: draw once.
      frame ||= requestAnimationFrame(() => {
        frame = 0
        view.plots.forEach((plot, index) => plot.setData([times, columns[index]] as never))
      })
    },
    destroy: () => {
      cancelAnimationFrame(frame)
      observer.disconnect()
      view.destroy()
    },
  }
}

const frame = () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve()))

/** Zooms and moves 120 times and returns the duration of each step, sorted. */
export async function measure(chart: Chart, info: DocumentInfo): Promise<number[]> {
  const total = info.end - info.start
  const steps: number[] = []
  for (let i = 0; i < 120; i++) {
    const span = total / 2 ** (i % 8)
    const start = info.start + (((i * 37) % 100) / 100) * (total - span)
    const before = performance.now()
    await chart.show(start, start + span)
    await frame()
    steps.push(performance.now() - before)
  }
  await chart.reset()
  await frame()
  return steps.sort((a, b) => a - b)
}
