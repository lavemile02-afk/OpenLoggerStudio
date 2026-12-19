import { createSignal, onMount } from 'solid-js'
import { createChart } from '../shared/chart.js'

export default function App() {
  const [status, setStatus] = createSignal('Loading')
  const [controls, setControls] = createSignal(null)
  let element

  onMount(() => {
    createChart(element, setStatus)
      .then(setControls)
      .catch((error) => setStatus(`Error: ${error}`))
  })

  return (
    <>
      <header>
        <h1>{controls()?.label ?? 'Open Logger Studio'}</h1>
        <span>{status()}</span>
        <button disabled={!controls()} onClick={() => controls().zoomIn()}>Zoom in</button>
        <button disabled={!controls()} onClick={() => controls().zoomOut()}>Zoom out</button>
        <button disabled={!controls()} onClick={() => controls().reset()}>All</button>
      </header>
      <main ref={element} />
    </>
  )
}
