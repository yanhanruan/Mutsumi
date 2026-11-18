/**
 * Runtime platform-capability state shared by every component in one webview.
 *
 * The Rust backend reports whether native integrations are available, degraded,
 * permission-gated, or unavailable. Consumers should hide controls only for an
 * explicit `unavailable`; a failed capability request fails open so a transient
 * IPC problem never removes established Windows features.
 *
 * Some capabilities are runtime state (on macOS the media adapter and the
 * current output device's volume control), so the backend emits
 * `platform-capabilities-changed` and every webview re-reads the contract.
 */

import { computed, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

export const CAPABILITIES_CHANGED_EVENT = 'platform-capabilities-changed'

export type CapabilityStatus =
  | 'available'
  | 'permissionRequired'
  | 'unavailable'
  | 'degraded'

export interface PlatformCapabilities {
  audioActivity:   CapabilityStatus
  mediaMetadata:   CapabilityStatus
  mediaTransport:  CapabilityStatus
  systemVolume:    CapabilityStatus
  idleDetection:   CapabilityStatus
  globalCursor:    CapabilityStatus
  atomicWindowGeometry: CapabilityStatus
  deepWebSearch:   CapabilityStatus
  hardwareDetails: CapabilityStatus
  revealInFolder:  CapabilityStatus
}

const capabilities = ref<PlatformCapabilities | null>(null)
const resolved = ref(false)
let request: Promise<void> | null = null
let subscribed = false

function fetchCapabilities(): Promise<void> {
  return invoke<PlatformCapabilities>('get_platform_capabilities')
    // A failed refresh keeps the last known contract; only a failed first read
    // leaves it null (fail open).
    .then(value => { capabilities.value = value })
    .catch(() => {})
    .finally(() => { resolved.value = true })
}

function subscribe() {
  if (subscribed) return
  subscribed = true
  try {
    void listen(CAPABILITIES_CHANGED_EVENT, () => { void fetchCapabilities() }).catch(() => {})
  } catch {
    // Outside a Tauri webview (unit tests) there is no event bridge.
  }
}

function loadOnce(): Promise<void> {
  if (request) return request
  request = fetchCapabilities()
  subscribe()
  return request
}

export function usePlatformCapabilities() {
  void loadOnce()

  const musicAvailable = computed(() => {
    if (!resolved.value || !capabilities.value) return true
    return capabilities.value.audioActivity !== 'unavailable'
      || capabilities.value.mediaMetadata !== 'unavailable'
      || capabilities.value.mediaTransport !== 'unavailable'
  })

  // An audio-only macOS implementation should animate the badge/pet without
  // exposing a dead now-playing panel. Fail open until capability resolution
  // so established Windows behaviour is never hidden by transient IPC errors.
  const musicPanelAvailable = computed(() => {
    if (!resolved.value || !capabilities.value) return true
    return capabilities.value.mediaMetadata !== 'unavailable'
      || capabilities.value.mediaTransport !== 'unavailable'
  })

  const audioActivityDegraded = computed(() =>
    capabilities.value?.audioActivity === 'degraded')

  // System volume/mute follow the current output device on macOS (HDMI and
  // AirPlay sinks often expose none). Fail open like the other controls.
  const systemVolumeAvailable = computed(() => {
    if (!resolved.value || !capabilities.value) return true
    return capabilities.value.systemVolume !== 'unavailable'
  })

  const idleScreensaverAvailable = computed(() => {
    if (!resolved.value || !capabilities.value) return true
    return capabilities.value.idleDetection === 'available'
  })

  return {
    capabilities,
    resolved,
    musicAvailable,
    musicPanelAvailable,
    audioActivityDegraded,
    systemVolumeAvailable,
    idleScreensaverAvailable,
  }
}
