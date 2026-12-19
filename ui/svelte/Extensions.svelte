<script lang="ts">
  import { invoke } from '@tauri-apps/api/core'
  import type { ExtensionInfo, Failure } from './bindings'
  import { en as t } from './i18n/en'

  let {
    list,
    changed,
  }: { list: ExtensionInfo[] | null; changed: () => Promise<void> } = $props()

  let chosen = $state.raw<ExtensionInfo | null>(null)
  let removing = $state('')
  let busy = $state(false)
  let error = $state('')

  async function run(action: () => Promise<void>) {
    if (busy) return
    busy = true
    error = ''
    try {
      await action()
    } catch (problem) {
      error = (problem as Partial<Failure>).message ?? String(problem)
    } finally {
      busy = false
    }
  }

  const choose = () =>
    run(async () => {
      chosen = await invoke<ExtensionInfo | null>('choose_extension')
    })

  const install = () =>
    run(async () => {
      chosen = null
      await invoke('install_extension')
      await changed()
    })

  const remove = (id: string) =>
    run(async () => {
      removing = ''
      await invoke('remove_extension', { id })
      await changed()
    })
</script>

{#snippet details(extension: ExtensionInfo)}
  <dl>
    <dt>{t.source}</dt><dd>{extension.id}</dd>
    {#if extension.license}<dt>{t.license}</dt><dd>{extension.license}</dd>{/if}
    <dt>{t.capabilities}</dt><dd>{extension.capabilities.join(', ')}</dd>
    <dt>{t.devices}</dt><dd>{extension.devices.join(', ') || t.none}</dd>
    <dt>{t.files}</dt><dd>{extension.files.join(', ') || t.none}</dd>
  </dl>
  {#if extension.writesToDevice}<p class="warning">{t.writesToDevice}</p>{/if}
{/snippet}

<button class="primary" onclick={choose} disabled={busy}>{t.installFromFile}</button>

{#if error}<p class="error" role="alert">{error}</p>{/if}

{#if chosen}
  <article class="confirm">
    <strong>{t.installQuestion(chosen.name, chosen.version)}</strong>
    {@render details(chosen)}
    <p>{t.declaredByAuthor}</p>
    <div class="bar">
      <button onclick={install} disabled={busy}>{t.install}</button>
      <button onclick={() => (chosen = null)}>{t.cancel}</button>
    </div>
  </article>
{/if}

{#if busy}<p class="dim" role="status">{t.working}</p>{/if}
{#if list && !list.length}<p class="dim">{t.noExtensions}</p>{/if}

{#each list ?? [] as extension}
  <details class="card">
    <summary>{extension.name} <span class="dim">{extension.version}</span></summary>
    {#if extension.problem}<p class="error">{extension.problem}</p>{/if}
    {#if extension.id}
      {@render details(extension)}
      <div class="bar">
        {#if removing === extension.id}
          <button onclick={() => remove(extension.id)} disabled={busy}>{t.confirmRemove}</button>
          <button onclick={() => (removing = '')}>{t.cancel}</button>
        {:else}
          <button onclick={() => (removing = extension.id)} disabled={busy}>{t.remove}</button>
        {/if}
      </div>
    {/if}
  </details>
{/each}
