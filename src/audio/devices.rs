//! Lists microphones and playback devices.

use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PropVariantToStringAlloc};
use windows::Win32::System::Com::*;

/// An active Windows audio endpoint.
#[derive(Clone, PartialEq, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
}

impl Device {
    /// True when the device looks like the VB-Audio virtual cable playback end.
    pub fn is_virtual_cable(&self) -> bool {
        self.name.to_lowercase().contains("cable input")
    }
}

pub fn inputs() -> Vec<Device> {
    list(eCapture)
}

pub fn outputs() -> Vec<Device> {
    list(eRender)
}

pub fn default_input() -> Option<String> {
    default(eCapture)
}

pub fn default_output() -> Option<String> {
    default(eRender)
}

pub(super) fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    super::init_com();
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

fn list(flow: EDataFlow) -> Vec<Device> {
    let read = || unsafe {
        let devices = enumerator()?.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        let mut list = Vec::new();
        for i in 0..devices.GetCount()? {
            // A device that vanishes while being read is simply left out.
            if let Ok(device) = devices.Item(i).and_then(|d| describe(&d)) {
                list.push(device);
            }
        }
        windows::core::Result::Ok(list)
    };
    let mut list = read().unwrap_or_default();
    list.sort_by_key(|d| d.name.to_lowercase());
    list
}

unsafe fn describe(device: &IMMDevice) -> windows::core::Result<Device> {
    let mut value = device.OpenPropertyStore(STGM_READ)?.GetValue(&PKEY_Device_FriendlyName)?;
    let name = PropVariantToStringAlloc(&value).map(|s| take(s));
    let _ = PropVariantClear(&mut value);
    Ok(Device { id: take(device.GetId()?), name: name? })
}

fn default(flow: EDataFlow) -> Option<String> {
    unsafe { Some(take(enumerator().ok()?.GetDefaultAudioEndpoint(flow, eConsole).ok()?.GetId().ok()?)) }
}

/// Copies a string allocated by Windows and frees it.
unsafe fn take(text: windows::core::PWSTR) -> String {
    let copy = text.to_string().unwrap_or_default();
    CoTaskMemFree(Some(text.0 as _));
    copy
}
