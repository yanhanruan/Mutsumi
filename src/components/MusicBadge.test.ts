import { beforeEach, describe, expect, it, vi } from 'vitest'
import { flushPromises, mount } from '@vue/test-utils'
import { setLocale } from '../i18n'
import { en } from '../i18n/locales/en'

type Listener = (event: { payload: unknown }) => void
const listeners = vi.hoisted(() => new Map<string, Listener>())

vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async (event: string, listener: Listener) => {
    listeners.set(event, listener)
    return vi.fn()
  }),
}))

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async () => null),
}))

vi.mock('lottie-web', () => ({
  default: { loadAnimation: () => ({ play: vi.fn(), stop: vi.fn(), destroy: vi.fn() }) },
}))

vi.mock('../composables/useAppConfig', async () => {
  const { ref } = await vi.importActual<typeof import('vue')>('vue')
  const config = ref({ characterSize: 'medium' })
  return { useAppConfig: () => ({ config }) }
})

vi.mock('../composables/usePlatformCapabilities', async () => {
  const { ref } = await vi.importActual<typeof import('vue')>('vue')
  const available = ref(true)
  return {
    usePlatformCapabilities: () => ({ musicPanelAvailable: available, systemVolumeAvailable: available }),
  }
})

import MusicBadge from './MusicBadge.vue'

const SESSIONS = [
  { id: 'com.apple.Music', name: 'Music', title: 'Song', artist: 'Band', playing: true },
  { id: 'com.google.Chrome', name: 'Google Chrome', title: 'Video', artist: 'Channel', playing: false },
  { id: 'chrome.exe', title: 'Tab', artist: '', playing: false },
]

function snapshot(overrides: Record<string, unknown> = {}) {
  return {
    active: true,
    title: 'Video',
    artist: 'Channel',
    status: 'paused',
    position_ms: 20_000,
    duration_ms: 60_000,
    can_next: true,
    can_prev: true,
    can_play: true,
    can_pause: true,
    can_seek: true,
    muted: false,
    volume: 0.5,
    app_id: 'com.google.Chrome',
    sessions: SESSIONS,
    ...overrides,
  }
}

const READ_ONLY = {
  read_only: true,
  can_next: false,
  can_prev: false,
  can_play: false,
  can_pause: false,
  can_seek: false,
}

async function openPanel(snap: ReturnType<typeof snapshot>) {
  const wrapper = mount(MusicBadge)
  await flushPromises()
  listeners.get('media-update')?.({ payload: snap })
  await wrapper.trigger('mouseenter')
  await flushPromises()
  return wrapper
}

function disabled(wrapper: Awaited<ReturnType<typeof openPanel>>, label: string): boolean {
  return wrapper.find(`button[aria-label="${label}"]`).attributes('disabled') !== undefined
}

describe('MusicBadge read-only sources (macOS)', () => {
  beforeEach(() => {
    setLocale('en')
    listeners.clear()
  })

  it('replaces the transport controls with an explanation but keeps mute', async () => {
    const wrapper = await openPanel(snapshot(READ_ONLY))

    expect(wrapper.find('.read-only-hint').text()).toBe(en.music.readOnlySource)
    for (const label of [en.music.prev, en.music.play, en.music.next, en.music.replay, en.music.skipBack, en.music.skipForward]) {
      expect(wrapper.find(`button[aria-label="${label}"]`).exists(), label).toBe(false)
    }
    expect(disabled(wrapper, en.music.mute)).toBe(false)
  })

  it('shows the progress of a read-only source without letting it seek', async () => {
    const wrapper = await openPanel(snapshot(READ_ONLY))

    const progress = wrapper.find('.progress')
    expect(progress.exists()).toBe(true)
    expect(progress.classes()).not.toContain('seekable')
    expect(wrapper.find('.seek-thumb').exists()).toBe(false)
    expect(wrapper.find('.times').text()).toContain('1:00')
  })

  it('keeps the controller unchanged when the backend sends no read_only (Windows)', async () => {
    const wrapper = await openPanel(snapshot())

    expect(wrapper.find('.read-only-hint').exists()).toBe(false)
    expect(disabled(wrapper, en.music.play)).toBe(false)
    expect(wrapper.find('.progress').classes()).toContain('seekable')
    expect(wrapper.find('.seek-thumb').exists()).toBe(true)
  })

  it('names sources by the backend app name, else by the id', async () => {
    const wrapper = await openPanel(snapshot())
    await wrapper.find('.src-toggle').trigger('click')

    const names = wrapper.findAll('.src-app').map(node => node.text())
    expect(names).toEqual(['Music', 'Google Chrome', 'Chrome'])
  })
})
