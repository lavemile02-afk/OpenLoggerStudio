<script lang="ts">
  import { Channel, invoke } from '@tauri-apps/api/core'
  import { onMount, tick } from 'svelte'
  import type {
    BatchProgress,
    BatchSummary,
    DeviceStatus,
    DocumentInfo,
    DownloadEvent,
    ExportRequest,
    ExtensionInfo,
    Failure,
    FormatInfo,
    ImportRequest,
    ScreenInfo,
    Startup,
  } from './bindings'
  import { createChart, createLiveChart, measure, type Chart, type LiveChart } from './chart'
  import Extensions from './Extensions.svelte'
  import { en as t } from './i18n/en'
  import LoggerPanel from './LoggerPanel.svelte'
  import Screen from './Screen.svelte'

  type Theme = 'system' | 'light' | 'dark'
  type Panel = 'logger' | 'files' | 'screens' | 'extensions' | 'settings'

  // Line drawings of the ribbon, 24 by 24.
  const icons: Record<Panel | 'details', string> = {
    logger: 'M12 3v12m-5-5 5 5 5-5M4 21h16',
    files: 'M3 6h6l2 3h10v10H3z',
    screens: 'M3 4h18v12H3zM8 20h8M12 16v4',
    extensions: 'M9 4h6v4h4v6h-4v6H9v-6H5V8h4z',
    settings:
      'M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6M12 3v3m0 12v3M3 12h3m12 0h3M6 6l2 2m8 8 2 2M18 6l-2 2m-8 8-2 2',
    details: 'M3 4h18v16H3zM15 4v16',
  }
  const panelNames: Record<Panel, string> = {
    logger: t.readLogger,
    files: t.files,
    screens: t.screens,
    extensions: t.extensions,
    settings: t.settings,
  }

  const stored = (key: string, otherwise: string) => localStorage.getItem(key) ?? otherwise

  let info = $state.raw<DocumentInfo | null>(null)
  let busy = $state(false)
  let message = $state('')
  let error = $state('')
  let askImport = $state(false)
  let drawn = $state(0)
  let batch = $state<{ done: number; total: number } | null>(null)
  let batchRunning = $state(false)
  let problems = $state<string[]>([])

  let panel = $state<Panel | ''>(stored('panel', 'logger') as Panel | '')
  let showDetails = $state(stored('details', 'yes') === 'yes')
  let extensions = $state.raw<ExtensionInfo[] | null>(null)
  let screens = $state.raw<ScreenInfo[]>([])
  /** The extension screen shown in place of the chart. */
  let screen = $state.raw<ScreenInfo | null>(null)
  let status = $state.raw<DeviceStatus | null>(null)
  /** The download in progress. */
  let transfer = $state<{ done: number; total: number | null; samples: number } | null>(null)

  /** The last format chosen, whether or not the document at hand allows it. */
  let chosenFormat = $state(stored('format', ''))
  let formatMenu = $state(false)
  let theme = $state<Theme>(stored('theme', 'system') as Theme)
  let offsetHours = $state<number | null>(null)
  let dateOrder = $state<ImportRequest['dateOrder']>('mdy')
  let delimiter = $state('')

  let element: HTMLElement
  let chart: Chart | null = null
  let live: LiveChart | null = null

  const importRequest = (): ImportRequest => ({
    utcOffsetMinutes: typeof offsetHours === 'number' ? Math.round(offsetHours * 60) : null,
    dateOrder,
    delimiter: delimiter || null,
  })
  const offered = $derived<FormatInfo[]>(info?.formats ?? [])
  /** Shown before any file is open. */
  let chosenLabel = $state(stored('formatLabel', ''))
  const format = $derived(offered.find((it) => it.id === chosenFormat) ?? offered[0])
  const exportRequest = (): ExportRequest => ({ format: format?.id ?? 'csv' })

  function chooseFormat(id: string) {
    chosenFormat = id
    chosenLabel = offered.find((it) => it.id === id)?.label ?? ''
    localStorage.setItem('formatLabel', chosenLabel)
    formatMenu = false
    localStorage.setItem('format', id)
  }

  function report(problem: unknown) {
    const failure = problem as Partial<Failure>
    error = failure.message ?? String(problem)
    askImport = failure.needsImportOptions === true
    if (askImport) panel = 'files'
  }

  /** Runs a command, one at a time, and shows what went wrong. */
  async function run(action: () => Promise<void>) {
    if (busy) return
    busy = true
    error = ''
    message = ''
    try {
      await action()
    } catch (problem) {
      report(problem)
    } finally {
      busy = false
    }
  }

  function clearChart() {
    chart?.destroy()
    chart = null
    live?.destroy()
    live = null
  }

  async function draw() {
    // A download draws its own chart.
    if (transfer) return
    clearChart()
    if (!info) return
    await tick()
    chart = createChart(element, info, t.time, (points) => (drawn = points), report)
    await chart.reset()
  }

  async function opened(document: DocumentInfo | null) {
    if (!document) return
    info = document
    askImport = false
    await draw()
  }

  const download = (extension: string, device: string) =>
    run(async () => {
      transfer = { done: 0, total: null, samples: 0 }
      const events = new Channel<DownloadEvent>()
      events.onmessage = (event) => {
        if (!transfer) return
        if (event.type === 'progress') {
          transfer.done = event.done
          transfer.total = event.total
        } else if (event.type === 'channels') {
          // The first samples: the chart starts again, empty.
          clearChart()
          info = null
          live = createLiveChart(element, event.channels, t.time)
        } else {
          transfer.samples += event.times.length
          live?.append(event.times, event.values)
        }
      }
      const before = info
      try {
        const document = await invoke<DocumentInfo>('download', { extension, device, events })
        transfer = null
        await opened(document)
      } catch (problem) {
        transfer = null
        info = before
        await draw()
        throw problem
      }
    })

  const open = () =>
    run(async () =>
      opened(await invoke<DocumentInfo | null>('open_dialog', { options: importRequest() })),
    )

  const openAgain = () =>
    run(async () => opened(await invoke<DocumentInfo>('reopen', { options: importRequest() })))

  const save = () =>
    run(async () => {
      const names = await invoke<string[] | null>('export_dialog', { request: exportRequest() })
      if (names) message = t.exported(names.join(', '))
    })

  const runBatch = (folder: boolean) =>
    run(async () => {
      problems = []
      batch = null
      const progress = new Channel<BatchProgress>()
      progress.onmessage = (step) => {
        batch = { done: step.done, total: step.total }
        batchRunning = step.done < step.total
        if (step.error) problems.push(`${step.name}: ${step.error}`)
        if (step.warning) problems.push(`${step.name}: ${step.warning}`)
      }
      const summary = await invoke<BatchSummary | null>('batch_dialog', {
        folder,
        request: exportRequest(),
        options: importRequest(),
        progress,
      })
      batchRunning = false
      if (summary) message = t.batchDone(summary.exported, summary.failed, summary.total)
    })

  const listExtensions = async () => {
    extensions = await invoke<ExtensionInfo[]>('extensions')
    screens = await invoke<ScreenInfo[]>('screens')
    if (!screens.some((it) => it.extension === screen?.extension && it.id === screen.id)) {
      screen = null
    }
  }

  /** Leaves the screen of an extension for the chart, which draws at its size. */
  async function showData() {
    screen = null
    await tick()
    await draw().catch(report)
  }

  /** Opening or reading from a screen ends on the chart when data arrived. */
  async function fromScreen(action: () => Promise<void>, leaves: boolean) {
    const before = info
    if (leaves) screen = null
    await tick()
    await action()
    if (leaves && info === before && error === '') await draw().catch(report)
  }

  const zoom = (factor: number) => chart?.zoom(factor).catch(report)
  const showAll = () => chart?.reset().catch(report)

  function show(next: Panel) {
    panel = panel === next ? '' : next
    localStorage.setItem('panel', panel)
  }

  function toggleDetails() {
    showDetails = !showDetails
    localStorage.setItem('details', showDetails ? 'yes' : 'no')
  }

  function keys(event: KeyboardEvent) {
    if (event.ctrlKey && event.key.toLowerCase() === 'o') {
      event.preventDefault()
      open()
    } else if (event.ctrlKey && event.key.toLowerCase() === 'e' && info) {
      event.preventDefault()
      save()
    } else if (event.key === 'Escape') {
      formatMenu = false
    } else if (!event.ctrlKey && !(event.target as Element).closest('input, select')) {
      const action = {
        '+': () => zoom(0.5),
        '-': () => zoom(2),
        '0': showAll,
        ArrowLeft: () => chart?.move(-0.25).catch(report),
        ArrowRight: () => chart?.move(0.25).catch(report),
      }[event.key]
      if (action) {
        event.preventDefault()
        action()
      }
    }
  }

  function applyTheme() {
    localStorage.setItem('theme', theme)
    if (theme === 'system') delete document.documentElement.dataset.theme
    else document.documentElement.dataset.theme = theme
  }

  // The chart reads its colors when it is made.
  async function changeTheme() {
    applyTheme()
    await draw().catch(report)
  }

  /** What the two indicators say. */
  const adapter = $derived(
    transfer ? 'reading' : status === null ? 'none' : status.adapter ? 'connected' : 'absent',
  )
  const logger = $derived(transfer ? 'reading' : status === null ? 'none' : status.logger)
  const states = {
    reading: t.stateReading,
    connected: t.stateConnected,
    absent: t.stateAbsent,
    unknown: t.stateUnknown,
    none: t.stateNone,
  }
  const percent = $derived(
    transfer?.total ? Math.floor((transfer.done / transfer.total) * 100) : null,
  )
  const number = (value: number | null) => (value === null ? '' : value.toFixed(3))

  onMount(() => {
    applyTheme()
    const system = matchMedia('(prefers-color-scheme: dark)')
    const redraw = () => draw().catch(report)
    system.addEventListener('change', redraw)
    listExtensions().catch(report)
    run(async () => {
      const interactive = await invoke<number>('elapsed_ms')
      const interactiveAt = Date.now()
      const start = await invoke<Startup>('startup')
      if (start.failure) report(start.failure)
      await opened(start.document)
      if (start.bench) await bench(interactive, interactiveAt)
    })
    return () => system.removeEventListener('change', redraw)
  })

  async function bench(interactive: number, interactiveAt: number) {
    const openedAt = await invoke<number>('elapsed_ms')
    const steps = info && chart ? await measure(chart, info) : []
    await invoke('bench_report', {
      text: JSON.stringify({
        // Wall clock, to compare with the time at which the program was launched.
        interactive_epoch_ms: interactiveAt,
        interface_ready_ms: Math.round(interactive),
        file_drawn_ms: Math.round(openedAt),
        samples: info?.samples ?? 0,
        points_drawn: drawn,
        step_median_ms: steps[Math.floor(steps.length / 2)],
        step_p95_ms: steps[Math.floor(steps.length * 0.95)],
        step_max_ms: steps[steps.length - 1],
      }),
    })
  }
</script>

<svelte:window
  onkeydown={keys}
  onclick={(event) => {
    if (!(event.target as Element).closest('.split')) formatMenu = false
  }}
/>

{#snippet icon(path: string)}
  <svg viewBox="0 0 24 24" aria-hidden="true"><path d={path} /></svg>
{/snippet}

{#snippet ribbon(name: Panel)}
  <button
    class:on={panel === name}
    title={panelNames[name]}
    aria-label={panelNames[name]}
    aria-expanded={panel === name}
    onclick={() => show(name)}
  >
    {@render icon(icons[name])}
  </button>
{/snippet}

<nav class="ribbon">
  {@render ribbon('logger')}
  {@render ribbon('files')}
  {@render ribbon('screens')}
  {@render ribbon('extensions')}
  <span class="grow"></span>
  {@render ribbon('settings')}
</nav>

<!-- Hidden rather than removed: the device watch goes on. -->
<aside class="side left" hidden={!panel}>
  {#if panel}<h2>{panelNames[panel]}</h2>{/if}

  <div class="stack" hidden={panel !== 'logger'}>
    <LoggerPanel
      extensions={extensions ?? []}
      reading={transfer !== null}
      {download}
      status={(next) => (status = next)}
    />
  </div>

  <div class="stack" hidden={panel !== 'files'}>
    <button class="primary" onclick={open} disabled={busy}>{t.open}</button>
    <button onclick={() => runBatch(false)} disabled={busy}>{t.batchFiles}</button>
    <button onclick={() => runBatch(true)} disabled={busy}>{t.batchFolder}</button>
    {#if askImport}
      <form
        class="stack card"
        onsubmit={(event) => {
          event.preventDefault()
          openAgain()
        }}
      >
        <strong>{t.importTitle}</strong>
        <label class="field">
          {t.utcOffset}
          <input type="number" min="-18" max="18" step="0.25" bind:value={offsetHours} />
        </label>
        <label class="field">
          {t.dateOrder}
          <select bind:value={dateOrder}>
            <option value="mdy">{t.mdy}</option>
            <option value="dmy">{t.dmy}</option>
            <option value="ymd">{t.ymd}</option>
          </select>
        </label>
        <label class="field">
          {t.delimiter}
          <select bind:value={delimiter}>
            <option value="">{t.automatic}</option>
            <option value=",">{t.comma}</option>
            <option value=";">{t.semicolon}</option>
            <option value={'\t'}>{t.tab}</option>
            <option value=" ">{t.space}</option>
          </select>
        </label>
        <button type="submit" disabled={busy}>{t.openAgain}</button>
        <button type="button" onclick={() => (askImport = false)}>{t.close}</button>
      </form>
    {/if}

    {#if batch}
      <div class="stack card">
        <progress max={batch.total} value={batch.done}></progress>
        <span>{t.batchProgress(batch.done, batch.total)}</span>
        {#if batchRunning}
          <button onclick={() => invoke('cancel_batch')}>{t.cancel}</button>
        {:else}
          <button onclick={() => ((batch = null), (problems = []))}>{t.close}</button>
        {/if}
        {#if problems.length}
          <ul>
            {#each problems as problem}
              <li>{problem}</li>
            {/each}
          </ul>
        {/if}
      </div>
    {/if}
  </div>

  <div class="stack" hidden={panel !== 'screens'}>
    {#if !screens.length}<p class="dim">{t.noScreens}</p>{/if}
    {#each screens as offered}
      <button
        class:primary={screen?.extension === offered.extension && screen.id === offered.id}
        onclick={() => (screen = offered)}
      >
        {offered.title}
      </button>
    {/each}
    {#if screen}<button onclick={showData}>{t.showData}</button>{/if}
  </div>

  <div class="stack" hidden={panel !== 'extensions'}>
    <Extensions list={extensions} changed={listExtensions} />
  </div>

  <div class="stack" hidden={panel !== 'settings'}>
    <label class="field">
      {t.theme}
      <select bind:value={theme} onchange={changeTheme}>
        <option value="system">{t.themeSystem}</option>
        <option value="light">{t.themeLight}</option>
        <option value="dark">{t.themeDark}</option>
      </select>
    </label>
  </div>
</aside>

<main>
  {#if screen}
    {#if error}<p class="error line" role="alert">{error}</p>{/if}
    <Screen
      {screen}
      {info}
      {theme}
      {showData}
      open={() => fromScreen(open, true)}
      batch={(folder) => fromScreen(() => runBatch(folder), false)}
      download={(extension, device) => fromScreen(() => download(extension, device), true)}
    />
  {/if}
  <div class="data" hidden={screen !== null}>
  <div class="head">
    {#if info}
      <h1>{info.title ?? info.name}</h1>
    {:else}
      <h1>{transfer ? t.readingTitle : t.appName}</h1>
    {/if}
    <span class="grow"></span>
    {#if info}
      <button onclick={() => zoom(0.5)}>{t.zoomIn}</button>
      <button onclick={() => zoom(2)}>{t.zoomOut}</button>
      <button onclick={showAll}>{t.showAll}</button>
    {/if}
    <div class="actions">
      <div class="split">
        <button onclick={save} disabled={busy || !info}>{t.exportAs(format?.label ?? chosenLabel)}</button>
        <button
          title={t.chooseFormat}
          aria-label={t.chooseFormat}
          aria-haspopup="menu"
          aria-expanded={formatMenu}
          disabled={!info}
        onclick={() => (formatMenu = !formatMenu)}
        >
          &#9662;
        </button>
        {#if formatMenu}
          <div class="menu" role="menu">
            {#each offered as choice}
              <button
                role="menuitemradio"
                aria-checked={choice.id === format?.id}
                onclick={() => chooseFormat(choice.id)}
              >
                {choice.label}
              </button>
            {/each}
          </div>
        {/if}
      </div>
      <button
        class="square"
        class:on={showDetails}
        title={t.details}
        aria-label={t.details}
        aria-expanded={showDetails}
        onclick={toggleDetails}
      >
        {@render icon(icons.details)}
      </button>
    </div>
  </div>

  {#if transfer}
    <div class="transfer" role="status">
      <span>{t.transferring}</span>
      {#if percent !== null}
        <progress max="100" value={percent}></progress>
        <strong>{percent} %</strong>
      {:else}
        <progress></progress>
      {/if}
      {#if transfer.samples}<span class="dim">{t.sampleCount(transfer.samples)}</span>{/if}
      <button onclick={() => invoke('cancel_download')}>{t.cancel}</button>
    </div>
  {/if}

  {#if error}<p class="error line" role="alert">{error}</p>{/if}
  {#if info?.warning}<p class="warning line" role="status">{info.warning}</p>{/if}

  <div class="plots" class:empty={!info && !transfer} aria-label={t.chart} role="img">
    <div bind:this={element}></div>
    {#if !info && !transfer}<p class="dim">{t.empty}</p>{/if}
  </div>
  </div>
</main>

{#if showDetails}
  <aside class="side right">
    {#if info}
      <details open>
        <summary>{t.channels}</summary>
        {#each info.channels as channel, index}
          <div class="row">
            <span class="dot" style:background="var(--series-{index % 4})"></span>
            {channel.label}
            <span class="dim unit">{channel.unit}</span>
          </div>
        {/each}
      </details>
      <details open>
        <summary>{t.recording}</summary>
        <dl>
          {#if info.model}<dt>{t.model}</dt><dd>{info.model}</dd>{/if}
          {#if info.serial}<dt>{t.serial}</dt><dd>{info.serial}</dd>{/if}
          <dt>{t.samples}</dt><dd>{info.samples}</dd>
          <dt>{t.events}</dt><dd>{info.events}</dd>
          {#if info.first}<dt>{t.from}</dt><dd>{info.first}</dd>{/if}
          {#if info.last}<dt>{t.to}</dt><dd>{info.last}</dd>{/if}
        </dl>
      </details>
      <details>
        <summary>{t.statistics}</summary>
        {#each info.channels as channel}
          <p>{channel.label}</p>
          <dl>
            <dt>{t.lowest}</dt><dd>{number(channel.min)} {channel.unit}</dd>
            <dt>{t.highest}</dt><dd>{number(channel.max)} {channel.unit}</dd>
            <dt>{t.mean}</dt><dd>{number(channel.mean)} {channel.unit}</dd>
          </dl>
        {/each}
      </details>
    {:else}
      <p class="dim">{t.noData}</p>
    {/if}
  </aside>
{/if}

<footer>
  <span class="indicator" data-state={adapter}>{t.adapter}: {states[adapter]}</span>
  <span class="indicator" data-state={logger}>
    {t.logger}: {states[logger]}{status?.label && !transfer ? ` (${status.label})` : ''}
  </span>
  <span class="grow"></span>
  <span aria-live="polite">{busy ? t.working : message}</span>
  {#if info}<span class="dim">{t.shown(drawn)}</span>{/if}
</footer>
