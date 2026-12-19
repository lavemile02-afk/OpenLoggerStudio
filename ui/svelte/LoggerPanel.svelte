<script lang="ts">
  import { invoke } from '@tauri-apps/api/core'
  import { onMount } from 'svelte'
  import type { DeviceInfo, DeviceStatus, ExtensionInfo } from './bindings'
  import { en as t } from './i18n/en'

  let {
    extensions,
    reading,
    download,
    status,
  }: {
    extensions: ExtensionInfo[]
    reading: boolean
    download: (extension: string, device: string) => void
    status: (status: DeviceStatus | null) => void
  } = $props()

  /** How often the devices are looked for. */
  const EVERY_MS = 3000

  let chosenExtension = $state('')
  let devices = $state.raw<DeviceInfo[]>([])
  let device = $state('')
  let looking = false

  const usable = $derived(
    extensions.filter((it) => it.capabilities.includes('download') && !it.problem),
  )
  const extension = $derived(
    usable.some((it) => it.id === chosenExtension) ? chosenExtension : (usable[0]?.id ?? ''),
  )

  /**
   * Lists the devices, then asks the chosen one how it is. Only a device the
   * user chose is spoken to; the simulated one is chosen by default.
   */
  async function look() {
    if (looking || reading) return
    looking = true
    try {
      if (!extension) {
        devices = []
        status(null)
        return
      }
      devices = await invoke<DeviceInfo[]>('devices', { extension })
      if (!device) device = devices.find((it) => it.id === 'simulated')?.id ?? ''
      status(device ? await invoke<DeviceStatus>('device_status', { extension, device }) : null)
    } catch {
      // A download started meanwhile, or the extension was removed.
    } finally {
      looking = false
    }
  }

  $effect(() => {
    // Look again at once when the choice changes.
    void [extension, device]
    look()
  })

  onMount(() => {
    const timer = setInterval(look, EVERY_MS)
    return () => clearInterval(timer)
  })
</script>

{#if !usable.length}
  <p class="dim">{t.noDriver}</p>
{:else}
  <label class="field">
    {t.extension}
    <select
      value={extension}
      onchange={(event) => {
        chosenExtension = event.currentTarget.value
        device = ''
      }}
      disabled={reading}
    >
      {#each usable as it}
        <option value={it.id}>{it.name}</option>
      {/each}
    </select>
  </label>
  <label class="field">
    {t.device}
    <select bind:value={device} disabled={reading}>
      <option value="">{t.chooseDevice}</option>
      {#each devices as found}
        <option value={found.id}>{found.label}</option>
      {/each}
    </select>
  </label>
  <button class="primary" onclick={() => download(extension, device)} disabled={reading || !device}>
    {t.download}
  </button>
{/if}
