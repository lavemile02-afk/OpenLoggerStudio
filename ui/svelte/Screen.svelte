<script lang="ts">
  // The screen of an extension, in a frame that can only send messages. What it
  // may ask for is listed here: nothing else of the application is within reach.
  import { convertFileSrc, invoke } from '@tauri-apps/api/core'
  import { onMount } from 'svelte'
  import type { DeviceInfo, DocumentInfo, Failure, ScreenInfo, ScreenValue } from './bindings'

  let {
    screen,
    info,
    theme,
    open,
    batch,
    download,
    showData,
  }: {
    screen: ScreenInfo
    info: DocumentInfo | null
    theme: string
    open: () => Promise<void>
    batch: (folder: boolean) => Promise<void>
    download: (extension: string, device: string) => Promise<void>
    showData: () => void
  } = $props()

  type Request = { ols: 1; id: number; method: string; params?: Record<string, unknown> }

  const COLORS = [
    'background',
    'panel',
    'raise',
    'line',
    'text',
    'dim',
    'accent',
    'on-accent',
    'good',
    'error',
    'warning',
  ]

  let frame: HTMLIFrameElement
  let source = $state('')
  let loads = 0

  function colors() {
    // A probe turns each theme variable into the color it has now.
    const probe = document.body.appendChild(document.createElement('span'))
    const found = Object.fromEntries(
      COLORS.map((name) => {
        probe.style.color = `var(--${name})`
        return [name, getComputedStyle(probe).color]
      }),
    )
    probe.remove()
    return found
  }

  const post = (message: unknown) => frame.contentWindow?.postMessage(message, '*')
  const context = () => ({ document: $state.snapshot(info), colors: colors() })

  async function answer(method: string, params: Record<string, unknown>) {
    const extension = screen.extension
    const text = (name: string) => String(params[name] ?? '')
    switch (method) {
      case 'context':
        return context()
      case 'devices':
        return invoke<DeviceInfo[]>('devices', { extension })
      case 'command':
        return invoke<string>('screen_command', {
          extension,
          name: text('name'),
          payload: text('payload'),
          device: text('device') || null,
        })
      case 'export':
        return invoke<string | null>('screen_export', {
          format: text('format'),
          options: (params.options ?? {}) as Record<string, ScreenValue>,
        })
      case 'open':
        return open()
      case 'batch':
        return batch(params.folder === true)
      case 'download':
        return download(extension, text('device'))
      case 'data':
        return showData()
      default:
        throw new Error(`unknown request: ${method}`)
    }
  }

  async function receive(event: MessageEvent<Request>) {
    // Only the frame shown here is listened to.
    if (event.source !== frame.contentWindow || event.data?.ols !== 1) return
    const { id, method, params } = event.data
    try {
      post({ ols: 1, id, ok: true, result: await answer(method, params ?? {}) })
    } catch (problem) {
      const message = (problem as Partial<Failure>).message ?? String(problem)
      post({ ols: 1, id, ok: false, error: message })
    }
  }

  $effect(() => {
    const { extension, id } = screen
    invoke('show_screen', { extension, screen: id }).then(() => {
      loads += 1
      source = `${convertFileSrc('screen', 'olsscreen')}?load=${loads}`
    })
  })

  $effect(() => {
    // The screen is told when the data or the theme changes.
    void [info, theme]
    post({ ols: 1, event: 'context', result: context() })
  })

  onMount(() => {
    const system = matchMedia('(prefers-color-scheme: dark)')
    const changed = () => post({ ols: 1, event: 'context', result: context() })
    system.addEventListener('change', changed)
    return () => system.removeEventListener('change', changed)
  })
</script>

<svelte:window onmessage={receive} />

<iframe class="screen" title={screen.title} sandbox="allow-scripts" src={source || null} bind:this={frame}
></iframe>
