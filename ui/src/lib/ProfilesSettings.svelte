<script lang="ts">
  /**
   * ProfilesSettings — manage browser-style profiles (#534).
   *
   * A profile is a fully separate storage universe (own accounts,
   * own encrypted cache, own settings) inside one install.  This is
   * where they are created, changed and deleted, and where the user
   * says which ones open at the start.  Switching the profile of a
   * window, or opening one in its own window, is in the menu at the
   * top left (`TopBar`, #535).
   *
   * All data flows through `profileStore`; every mutation makes the
   * backend broadcast `profiles-changed`, which reloads the store —
   * so this component never patches the list locally.
   */

  import * as api from './api'
  import type { Profile, ProfileIdentity, StartupMode } from './api'
  import { profileStore } from './profileStore.svelte'
  import ColorChoice from './ColorChoice.svelte'
  import EmojiPicker from './EmojiPicker.svelte'
  import DeleteDialog from './DeleteDialog.svelte'
  import Icon, { type IconName } from './Icon.svelte'
  import ProfileGlyph from './ProfileGlyph.svelte'
  import Select from './Select.svelte'
  import SettingRow from './SettingRow.svelte'
  import { formatError } from './errors'
  import { m } from '../paraglide/messages'

  const profiles = $derived(profileStore.profiles)
  const currentId = $derived(profileStore.currentId)
  const startupMode = $derived(profileStore.startupMode)

  // Fresh snapshot on panel mount — the store is already live via
  // App's init, but the user may have had the app open a while.
  $effect(() => {
    void profileStore.load()
  })

  let opError = $state('')

  // ── Create and change ────────────────────────────────────────
  // All names are registered `IconName`s, no new drawings.
  const PRESET_ICONS: IconName[] = [
    'contacts', 'group', 'team', 'address-book',
    'email-envelope', 'global-inbox', 'star', 'sun',
    'cloud', 'lock', 'notes', 'ai',
    // #552 — everyday-life profile identities
    'briefcase', 'suitcase', 'plane', 'home',
    'heart', 'graduation-cap', 'gamepad', 'music-note',
  ]

  /** The open dialog; without an ID the profile is new. */
  let draft = $state<(ProfileIdentity & { id: string | null }) | null>(null)
  let emojiOpen = $state(false)
  let busy = $state(false)
  let draftError = $state('')

  function open(profile?: Profile) {
    draft = profile
      ? { id: profile.id, name: profile.name, icon: $state.snapshot(profile.icon), color: profile.color }
      : { id: null, name: '', icon: { kind: 'named', value: 'contacts' }, color: null }
    emojiOpen = false
    draftError = ''
  }

  async function save() {
    if (!draft || busy) return
    const { id, ...entered } = $state.snapshot(draft)
    const identity = { ...entered, name: entered.name.trim() }
    if (!identity.name) return
    busy = true
    draftError = ''
    try {
      if (id) await api.profiles.updateProfile({ id, identity })
      else await api.profiles.createProfile({ identity })
      draft = null
    } catch (e) {
      draftError = formatError(e)
    } finally {
      busy = false
    }
  }

  // ── Delete ───────────────────────────────────────────────────
  /** The backend refuses these too — mirroring the policy here
   *  lets the button say why instead of failing after the click. */
  function deleteBlockedReason(profile: Profile): string {
    if (profiles.length <= 1) return m.profiles_delete_last_hint()
    if (profile.id === currentId) return m.profiles_delete_current_hint()
    return ''
  }

  let deleteConfirm = $state<Profile | null>(null)
  let deleteBusy = $state(false)
  let deleteError = $state('')

  async function confirmDelete() {
    if (!deleteConfirm || deleteBusy) return
    deleteBusy = true
    deleteError = ''
    try {
      await api.profiles.deleteProfile({ id: deleteConfirm.id })
      deleteConfirm = null
    } catch (e) {
      deleteError = formatError(e)
    } finally {
      deleteBusy = false
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape' || busy || deleteBusy) return
    draft = null
    deleteConfirm = null
  }

  // ── Startup mode ─────────────────────────────────────────────
  const startupKind = $derived(startupMode.mode)
  /** Which profiles the "fixed" checklist shows as pinned (#552):
   *  the saved set, else a sensible one-profile default for the
   *  moment the user switches the primary select over to "fixed". */
  const fixedProfileIds = $derived(
    startupMode.mode === 'fixed'
      ? startupMode.id
      : currentId != null
        ? [currentId]
        : profiles[0]
          ? [profiles[0].id]
          : [],
  )

  async function applyStartupMode(mode: StartupMode) {
    opError = ''
    try {
      await api.profiles.setStartupMode({ mode })
    } catch (e) {
      opError = formatError(e)
    }
  }

  function onStartupKindChange(kind: string) {
    if (kind === 'fixed') {
      if (fixedProfileIds.length > 0) void applyStartupMode({ mode: 'fixed', id: [...fixedProfileIds] })
    } else {
      void applyStartupMode({ mode: kind === 'all' ? 'all' : 'last_used' })
    }
  }

  /** Pin / unpin one profile in the fixed set.  The last pinned
   *  profile can't be removed — "open nothing at startup"
   *  isn't a mode, and the backend rejects an empty list too. */
  function toggleFixedProfile(id: string) {
    const next = fixedProfileIds.includes(id)
      ? fixedProfileIds.filter((x) => x !== id)
      : [...fixedProfileIds, id]
    if (next.length === 0) return
    void applyStartupMode({ mode: 'fixed', id: next })
  }
</script>

<svelte:window {onkeydown} />

{#if opError}
  <div class="uk-note err" role="alert"><span class="uk-tx">{opError}</span></div>
{/if}

<section>
  <p class="uk-hint pb-2">{m.profiles_intro()}</p>
  {#each profiles as profile (profile.id)}
    {const blocked = $derived(deleteBlockedReason(profile))}
    <div class="uk-sr">
      <span class="uk-av" style="width: 34px; height: 34px"><ProfileGlyph icon={profile.icon} size={18} /></span>
      <div class="uk-tx">
        <div class="uk-el">{profile.name}</div>
        {#if profile.id === currentId}<span>{m.profiles_current_badge()}</span>{/if}
      </div>
      <div class="uk-r flex-none">
        <button class="uk-btn sml" onclick={() => open(profile)}>{m.account_settings_edit()}</button>
        {#if !blocked}
          <button
            class="uk-btn sml dng"
            onclick={() => {
              deleteError = ''
              deleteConfirm = profile
            }}
          >
            {m.profiles_menu_delete()}
          </button>
        {/if}
      </div>
    </div>
  {/each}
  <div class="pt-3"><button class="uk-btn sml" onclick={() => open()}>{m.profiles_new_button()}</button></div>
</section>

<section>
  <h2>{m.profiles_startup_title()}</h2>
  <SettingRow label={m.profiles_startup_label()}>
    <Select
      class="w-[240px]"
      ariaLabel={m.profiles_startup_label()}
      value={startupKind}
      options={[
        { value: 'last_used', label: m.profiles_startup_last_used() },
        { value: 'all', label: m.profiles_startup_all() },
        { value: 'fixed', label: m.profiles_startup_fixed() },
      ]}
      onchange={(v) => onStartupKindChange(v)}
    />
  </SettingRow>
  {#if startupKind === 'fixed'}
    <!-- The first pinned profile becomes the primary window (#552). -->
    <ul class="uk-col mt-2 rounded-xl bg-(--uk-raised) px-4 py-1.5" aria-label={m.profiles_startup_fixed_label()}>
      {#each profiles as p (p.id)}
        {const pinned = $derived(fixedProfileIds.includes(p.id))}
        <li>
          <button
            class="uk-r min-h-10 w-full text-start"
            role="checkbox"
            aria-checked={pinned}
            disabled={pinned && fixedProfileIds.length === 1}
            title={pinned && fixedProfileIds.length === 1 ? m.profiles_startup_fixed_last_hint() : undefined}
            onclick={() => toggleFixedProfile(p.id)}
          >
            <span class={['uk-cb', pinned && 'y']}><Icon name="check" size={14} /></span>
            <ProfileGlyph icon={p.icon} size={18} />
            <span class="uk-el">{p.name}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</section>

{#if draft}
  <div
    class="uk-veil dim"
    role="dialog"
    aria-modal="true"
    aria-labelledby="profile-dialog-title"
    tabindex="-1"
    onmousedown={(e) => {
      if (e.target === e.currentTarget && !busy) draft = null
    }}
  >
    <div class="uk-dlg max-h-[min(85vh,var(--uk-dlg-h))] overflow-y-auto">
      <h2 class="uk-h2 mb-0!" id="profile-dialog-title">{draft.id ? m.profiles_edit_title() : m.profiles_create_title()}</h2>
      <div class="uk-col gap-1.5">
        <label class="uk-lab" for="profile-name">{m.profiles_name_label()}</label>
        <!-- svelte-ignore a11y_autofocus -->
        <input
          id="profile-name"
          type="text"
          class="uk-fld"
          placeholder={m.profiles_name_placeholder()}
          bind:value={draft.name}
          autofocus
          onkeydown={(e) => {
            if (e.key === 'Enter') void save()
          }}
        />
      </div>
      <div class="uk-col gap-1.5">
        <span class="uk-lab">{m.profiles_icon_label()}</span>
        <div class="flex flex-wrap gap-1">
          {#each PRESET_ICONS as name (name)}
            {const active = $derived(draft.icon.kind === 'named' && draft.icon.value === name)}
            <button
              type="button"
              class={['uk-ib', active && 'on']}
              title={name}
              aria-label={name}
              aria-pressed={active}
              onclick={() => (draft!.icon = { kind: 'named', value: name })}
            >
              <Icon {name} size={18} />
            </button>
          {/each}
          <button
            type="button"
            class={['uk-btn sml h-9!', draft.icon.kind === 'emoji' ? 'sel' : 'q']}
            aria-expanded={emojiOpen}
            onclick={() => (emojiOpen = !emojiOpen)}
          >
            {#if draft.icon.kind === 'emoji'}{draft.icon.value}{:else}{m.profiles_icon_emoji_label()}{/if}
          </button>
        </div>
        {#if emojiOpen}
          <EmojiPicker
            value={draft.icon.kind === 'emoji' ? draft.icon.value : null}
            widthClass="w-full"
            allowClear={false}
            onclose={() => (emojiOpen = false)}
            onpick={(emoji) => {
              if (emoji) draft!.icon = { kind: 'emoji', value: emoji }
              emojiOpen = false
            }}
          />
        {/if}
      </div>
      <div class="uk-col gap-1.5">
        <div class="uk-r justify-between">
          <span class="uk-lab">{m.profiles_color_label()}</span>
          <button
            type="button"
            class={['uk-btn sml', draft.color ? 'q' : 'sel']}
            aria-pressed={!draft.color}
            onclick={() => (draft!.color = null)}
          >
            {m.profiles_color_auto()}
          </button>
        </div>
        <ColorChoice value={draft.color} custom onpick={(color) => (draft!.color = color)} />
        <p class="uk-hint">{m.profiles_color_hint()}</p>
      </div>
      {#if draftError}
        <div class="uk-note err" role="alert"><span class="uk-tx">{draftError}</span></div>
      {/if}
      <div class="uk-r justify-end">
        <button class="uk-btn q" disabled={busy} onclick={() => (draft = null)}>{m.profiles_create_cancel()}</button>
        <button class="uk-btn pri" disabled={busy || draft.name.trim() === ''} onclick={() => void save()}>
          {draft.id ? m.account_settings_save() : m.profiles_create_confirm()}
        </button>
      </div>
    </div>
  </div>
{/if}

{#if deleteConfirm}
  <DeleteDialog
    title={m.profiles_delete_title()}
    text={m.profiles_delete_body({ name: deleteConfirm.name })}
    label={deleteBusy ? m.profiles_delete_busy() : m.profiles_delete_confirm()}
    busy={deleteBusy}
    error={deleteError}
    onconfirm={() => void confirmDelete()}
    oncancel={() => (deleteConfirm = null)}
  />
{/if}
