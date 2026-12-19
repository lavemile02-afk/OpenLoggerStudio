// Everything that does not depend on the interface framework.
import { invoke } from '@tauri-apps/api/core'
import uPlot from 'uplot'
import 'uplot/dist/uPlot.min.css'

export async function createChart(element, onStatus) {
  const [label, total, bench] = await invoke('describe')
  const width = () => Math.max(300, element.clientWidth)

  async function load(start, end) {
    const buffer = await invoke('window_of', { start, end, maxPoints: 2 * width() })
    const half = buffer.byteLength / 16
    return [new Float64Array(buffer, 0, half), new Float64Array(buffer, half * 8, half)]
  }

  const options = {
    width: width(),
    height: 520,
    series: [{}, { label, stroke: '#2a7ae2', width: 1, points: { show: false } }],
    cursor: { drag: { x: false, y: false } },
  }
  let range = [0, total]
  const plot = new uPlot(options, await load(0, total), element)

  async function show(start, end) {
    const span = Math.min(total, Math.max(10, Math.round(end - start)))
    const from = Math.min(Math.max(0, Math.round(start)), total - span)
    range = [from, from + span]
    plot.setData(await load(range[0], range[1]))
    onStatus(`${span.toLocaleString('en')} of ${total.toLocaleString('en')} points`)
  }

  const zoom = (factor) => {
    const middle = (range[0] + range[1]) / 2
    const half = ((range[1] - range[0]) * factor) / 2
    return show(middle - half, middle + half)
  }

  const controls = {
    label,
    zoomIn: () => zoom(0.5),
    zoomOut: () => zoom(2),
    reset: () => show(0, total),
  }
  await show(0, total)
  if (bench) await measure(controls, plot, show, total)
  return controls
}

const frame = () => new Promise((resolve) => requestAnimationFrame(() => resolve()))

async function measure(controls, plot, show, total) {
  const ready = performance.now()
  const steps = []
  for (let i = 0; i < 120; i++) {
    const span = total / 2 ** (i % 8)
    const start = ((i * 37) % 100) / 100 * (total - span)
    const before = performance.now()
    await show(start, start + span)
    await frame()
    steps.push(performance.now() - before)
  }
  steps.sort((a, b) => a - b)
  await controls.reset()
  await frame()
  await invoke('report', {
    text: JSON.stringify({
      points: total,
      ready_ms: Math.round(ready),
      step_median_ms: steps[Math.floor(steps.length / 2)],
      step_p95_ms: steps[Math.floor(steps.length * 0.95)],
      step_max_ms: steps[steps.length - 1],
      image: plot.ctx.canvas.toDataURL('image/png'),
    }),
  })
}
