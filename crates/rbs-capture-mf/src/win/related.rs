//! The Windows half of camera to microphone pairing (ADR-0096 decision 5): the
//! container id of a camera, from its symbolic link through the configuration
//! manager, and of every active audio capture endpoint, from its property store. The
//! choice is [`crate::pairing::paired_endpoint`].
//!
//! Runs only while targets are listed (ADR-0096 decision 10), on the caller's thread,
//! in the multithreaded apartment the adapter keeps alive. Every failure pairs nothing:
//! the camera is listed without a microphone, as before.

use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Device_Interface_PropertyW, CM_LOCATE_DEVNODE_NORMAL,
    CM_Locate_DevNodeW, CR_SUCCESS,
};
use windows::Win32::Devices::Properties::{
    DEVPKEY_Device_ContainerId, DEVPKEY_Device_InstanceId, DEVPROP_TYPE_GUID, DEVPROP_TYPE_STRING,
    DEVPROPTYPE,
};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::{
    DEVICE_STATE_ACTIVE, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree, STGM_READ};
use windows::Win32::System::Variant::VT_CLSID;
use windows::core::{GUID, HSTRING, PCWSTR};

/// `PKEY_Device_ContainerId` of an endpoint's property store (the same key as
/// `DEVPKEY_Device_ContainerId`).
const CONTAINER_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x8c7e_d206_3f8a_4827_b3ab_ae9e_1fae_fc6c),
    pid: 2,
};

/// The prefix the WASAPI audio adapter (`org.rbs.audio.wasapi`) puts before an input
/// endpoint's `IMMDevice::GetId`, so the related id resolves there (ADR-0096 decision
/// 5: an opaque id the audio adapter can resolve).
const INPUT_PREFIX: &str = "capture:";

/// The audio input that belongs with the camera at `link`, as the audio adapter's
/// endpoint id.
pub(super) fn microphone_of(link: &str, inputs: &[(String, Option<u128>)]) -> Option<String> {
    crate::pairing::paired_endpoint(camera_container(link), inputs).map(str::to_owned)
}

/// Every active audio capture endpoint with its container id. Empty when the audio
/// system cannot be asked.
pub(super) fn inputs() -> Vec<(String, Option<u128>)> {
    // SAFETY: plain COM activation of the system MMDevice enumerator, in the MTA the
    // adapter keeps alive (`CoIncrementMTAUsage`).
    let Ok(enumerator) = (unsafe {
        CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
    }) else {
        return Vec::new();
    };
    // SAFETY: plain COM calls on live interfaces.
    let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) })
    else {
        return Vec::new();
    };
    // SAFETY: as above.
    let count = unsafe { collection.GetCount() }.unwrap_or(0);
    (0..count)
        // SAFETY: `i` is below the collection's count.
        .filter_map(|i| unsafe { collection.Item(i) }.ok())
        .filter_map(|device| {
            let id = endpoint_id(&device)?;
            Some((format!("{INPUT_PREFIX}{id}"), endpoint_container(&device)))
        })
        .collect()
}

fn endpoint_id(device: &IMMDevice) -> Option<String> {
    // SAFETY: plain COM call on a live interface.
    let p = unsafe { device.GetId() }.ok()?;
    if p.is_null() {
        return None;
    }
    // SAFETY: a NUL-terminated string allocated by COM, freed right after.
    let id = unsafe { p.to_string() }.ok();
    // SAFETY: `p` came from CoTaskMemAlloc (the contract of `GetId`).
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    id.filter(|s| !s.is_empty())
}

fn endpoint_container(device: &IMMDevice) -> Option<u128> {
    // SAFETY: plain COM calls on live interfaces. The union member is read only when
    // `vt` says it holds a CLSID pointer, and the PROPVARIANT is cleared after use.
    unsafe {
        let store = device.OpenPropertyStore(STGM_READ).ok()?;
        let mut value = store.GetValue(&CONTAINER_ID).ok()?;
        let inner = &value.Anonymous.Anonymous;
        let guid = (inner.vt == VT_CLSID && !inner.Anonymous.puuid.is_null())
            .then(|| (*inner.Anonymous.puuid).to_u128());
        let _ = PropVariantClear(&mut value);
        guid
    }
}

/// The container id of the device behind a camera's symbolic link: the interface's
/// device instance, then that device node's container.
fn camera_container(link: &str) -> Option<u128> {
    let link = HSTRING::from(link);
    let instance = interface_instance_id(&link)?;
    let mut node = 0u32;
    // SAFETY: valid out pointer and a NUL-terminated instance id that outlives the call.
    let located = unsafe {
        CM_Locate_DevNodeW(
            &mut node,
            PCWSTR(instance.as_ptr()),
            CM_LOCATE_DEVNODE_NORMAL,
        )
    };
    if located != CR_SUCCESS {
        return None;
    }
    let mut kind = DEVPROPTYPE::default();
    let mut guid = GUID::zeroed();
    let mut size = std::mem::size_of::<GUID>() as u32;
    // SAFETY: the buffer is a GUID of `size` bytes; the call writes at most that.
    let got = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            &DEVPKEY_Device_ContainerId,
            &mut kind,
            Some((&raw mut guid).cast::<u8>()),
            &mut size,
            0,
        )
    };
    (got == CR_SUCCESS && kind == DEVPROP_TYPE_GUID).then(|| guid.to_u128())
}

/// The device instance id of interface `link`, NUL-terminated.
fn interface_instance_id(link: &HSTRING) -> Option<Vec<u16>> {
    let mut kind = DEVPROPTYPE::default();
    let mut size = 0u32;
    // SAFETY: a size query: no buffer, valid out pointers. It answers
    // CR_BUFFER_SMALL with the size needed.
    let _ = unsafe {
        CM_Get_Device_Interface_PropertyW(
            link,
            &DEVPKEY_Device_InstanceId,
            &mut kind,
            None,
            &mut size,
            0,
        )
    };
    if size == 0 || !size.is_multiple_of(2) {
        return None;
    }
    let mut buffer = vec![0u16; size as usize / 2];
    // SAFETY: the buffer holds `size` bytes, as the query above asked for.
    let got = unsafe {
        CM_Get_Device_Interface_PropertyW(
            link,
            &DEVPKEY_Device_InstanceId,
            &mut kind,
            Some(buffer.as_mut_ptr().cast::<u8>()),
            &mut size,
            0,
        )
    };
    if got != CR_SUCCESS || kind != DEVPROP_TYPE_STRING {
        return None;
    }
    // Keep it NUL-terminated for the next call.
    if buffer.last() != Some(&0) {
        buffer.push(0);
    }
    Some(buffer)
}
