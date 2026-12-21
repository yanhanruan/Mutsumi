//! macOS system output volume and mute via public CoreAudio device properties.
//!
//! Windows drives the render endpoint's master volume/mute; the macOS
//! equivalent is the default output device's `kAudioDevicePropertyVolumeScalar`
//! and `kAudioDevicePropertyMute` in the output scope. Whether those properties
//! exist — and on which element — is up to the device: built-in speakers expose
//! a main element, some USB/HDMI devices only expose per-channel volume, and
//! some (many HDMI / AirPlay sinks) expose none at all. Every call re-resolves
//! the current default device so output switches are picked up without a
//! listener, and an absent property is reported as unavailable, never faked.

use std::ffi::c_void;
use std::mem::size_of;

type AudioObjectId = u32;
type OsStatus = i32;

const NO_ERR: OsStatus = 0;
const AUDIO_OBJECT_UNKNOWN: AudioObjectId = 0;
const AUDIO_OBJECT_SYSTEM_OBJECT: AudioObjectId = 1;

const fn fourcc(bytes: [u8; 4]) -> u32 {
    ((bytes[0] as u32) << 24) | ((bytes[1] as u32) << 16) | ((bytes[2] as u32) << 8) | bytes[3] as u32
}

// Values from the public CoreAudio AudioHardware headers.
const DEFAULT_OUTPUT_DEVICE: u32 = fourcc(*b"dOut");
const VOLUME_SCALAR: u32 = fourcc(*b"volm");
const MUTE: u32 = fourcc(*b"mute");
const SCOPE_GLOBAL: u32 = fourcc(*b"glob");
const SCOPE_OUTPUT: u32 = fourcc(*b"outp");
const ELEMENT_MAIN: u32 = 0;
/// Stereo channel elements used when a device has no main volume element.
const STEREO_CHANNELS: [u32; 2] = [1, 2];

#[repr(C)]
#[derive(Clone, Copy)]
struct PropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

#[link(name = "CoreAudio", kind = "framework")]
extern "C" {
    fn AudioObjectHasProperty(object_id: AudioObjectId, address: *const PropertyAddress) -> u8;
    fn AudioObjectIsPropertySettable(
        object_id: AudioObjectId,
        address: *const PropertyAddress,
        settable: *mut u8,
    ) -> OsStatus;
    fn AudioObjectGetPropertyData(
        object_id: AudioObjectId,
        address: *const PropertyAddress,
        qualifier_data_size: u32,
        qualifier_data: *const c_void,
        data_size: *mut u32,
        data: *mut c_void,
    ) -> OsStatus;
    fn AudioObjectSetPropertyData(
        object_id: AudioObjectId,
        address: *const PropertyAddress,
        qualifier_data_size: u32,
        qualifier_data: *const c_void,
        data_size: u32,
        data: *const c_void,
    ) -> OsStatus;
}

/// Which elements carry a settable property on the current device.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Elements {
    Main,
    Channels(Vec<u32>),
    None,
}

/// Pure selection: prefer the main element, otherwise every settable stereo
/// channel. `settable(element)` reports whether the property exists and can be
/// written on that element.
fn pick_elements(settable: impl Fn(u32) -> bool) -> Elements {
    if settable(ELEMENT_MAIN) {
        return Elements::Main;
    }
    let channels: Vec<u32> = STEREO_CHANNELS.iter().copied().filter(|&c| settable(c)).collect();
    if channels.is_empty() { Elements::None } else { Elements::Channels(channels) }
}

fn address(selector: u32, scope: u32, element: u32) -> PropertyAddress {
    PropertyAddress { selector, scope, element }
}

fn read_scalar<T: Copy + Default>(object: AudioObjectId, addr: PropertyAddress) -> Option<T> {
    let expected = size_of::<T>() as u32;
    let mut size = expected;
    let mut value = T::default();
    let status = unsafe {
        AudioObjectGetPropertyData(object, &addr, 0, std::ptr::null(), &mut size, (&mut value as *mut T).cast())
    };
    (status == NO_ERR && size == expected).then_some(value)
}

fn write_scalar<T: Copy>(object: AudioObjectId, addr: PropertyAddress, value: T) -> Result<(), String> {
    let status = unsafe {
        AudioObjectSetPropertyData(
            object,
            &addr,
            0,
            std::ptr::null(),
            size_of::<T>() as u32,
            (&value as *const T).cast(),
        )
    };
    if status == NO_ERR { Ok(()) } else { Err(format!("CoreAudio rejected the change (OSStatus {status})")) }
}

fn is_settable(device: AudioObjectId, selector: u32, element: u32) -> bool {
    let addr = address(selector, SCOPE_OUTPUT, element);
    if unsafe { AudioObjectHasProperty(device, &addr) } == 0 {
        return false;
    }
    let mut settable = 0u8;
    let status = unsafe { AudioObjectIsPropertySettable(device, &addr, &mut settable) };
    status == NO_ERR && settable != 0
}

fn default_output_device() -> Option<AudioObjectId> {
    read_scalar::<u32>(AUDIO_OBJECT_SYSTEM_OBJECT, address(DEFAULT_OUTPUT_DEVICE, SCOPE_GLOBAL, ELEMENT_MAIN))
        .filter(|&device| device != AUDIO_OBJECT_UNKNOWN)
}

fn elements(device: AudioObjectId, selector: u32) -> Elements {
    pick_elements(|element| is_settable(device, selector, element))
}

fn element_list(elements: &Elements) -> Vec<u32> {
    match elements {
        Elements::Main => vec![ELEMENT_MAIN],
        Elements::Channels(channels) => channels.clone(),
        Elements::None => Vec::new(),
    }
}

/// Mean of the readable values, clamped to 0.0–1.0; `None` when nothing reads.
fn mean_volume(values: &[f32]) -> Option<f32> {
    if values.is_empty() {
        return None;
    }
    Some((values.iter().sum::<f32>() / values.len() as f32).clamp(0.0, 1.0))
}

/// Whether the current default output device exposes a settable volume.
pub fn volume_available() -> bool {
    default_output_device().is_some_and(|device| elements(device, VOLUME_SCALAR) != Elements::None)
}

/// Current `(muted, volume)` of the default output device. Missing properties
/// read as not-muted / `None` volume so the caller can report unavailability.
pub fn read() -> (bool, Option<f32>) {
    let Some(device) = default_output_device() else { return (false, None) };
    let volumes: Vec<f32> = element_list(&elements(device, VOLUME_SCALAR))
        .into_iter()
        .filter_map(|element| read_scalar::<f32>(device, address(VOLUME_SCALAR, SCOPE_OUTPUT, element)))
        .collect();
    let muted = element_list(&elements(device, MUTE))
        .into_iter()
        .filter_map(|element| read_scalar::<u32>(device, address(MUTE, SCOPE_OUTPUT, element)))
        .any(|value| value != 0);
    (muted, mean_volume(&volumes))
}

/// Set the default output device's volume (0.0–1.0) on every volume element.
pub fn set_volume(level: f32) -> Result<(), String> {
    let device = default_output_device().ok_or("no default output device")?;
    let targets = element_list(&elements(device, VOLUME_SCALAR));
    if targets.is_empty() {
        return Err("the current output device has no adjustable volume".into());
    }
    let level = level.clamp(0.0, 1.0);
    for element in targets {
        write_scalar(device, address(VOLUME_SCALAR, SCOPE_OUTPUT, element), level)?;
    }
    Ok(())
}

/// Toggle the default output device's mute; returns the new muted state.
pub fn toggle_mute() -> Result<bool, String> {
    let device = default_output_device().ok_or("no default output device")?;
    let targets = element_list(&elements(device, MUTE));
    if targets.is_empty() {
        return Err("the current output device cannot be muted".into());
    }
    let (muted, _) = read();
    let next = !muted;
    for element in targets {
        write_scalar(device, address(MUTE, SCOPE_OUTPUT, element), u32::from(next))?;
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_the_main_element() {
        assert_eq!(pick_elements(|_| true), Elements::Main);
    }

    #[test]
    fn falls_back_to_settable_stereo_channels() {
        assert_eq!(pick_elements(|e| e == 1 || e == 2), Elements::Channels(vec![1, 2]));
        assert_eq!(pick_elements(|e| e == 2), Elements::Channels(vec![2]));
    }

    #[test]
    fn reports_no_control_when_nothing_is_settable() {
        assert_eq!(pick_elements(|_| false), Elements::None);
        assert!(element_list(&Elements::None).is_empty());
    }

    #[test]
    fn averages_and_clamps_channel_volumes() {
        assert_eq!(mean_volume(&[]), None);
        assert_eq!(mean_volume(&[0.25, 0.75]), Some(0.5));
        assert_eq!(mean_volume(&[1.5]), Some(1.0));
    }

    /// Read-only smoke against the real default output device.
    #[test]
    #[ignore = "reads the host's real audio hardware"]
    fn reads_the_default_output_device() {
        let (muted, volume) = read();
        println!("available={} muted={muted} volume={volume:?}", volume_available());
    }
}
