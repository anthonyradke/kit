//! Core Audio endpoint notifications. Leave enumeration and policy changes
//! to the worker, outside Windows' callback.

use std::panic::{catch_unwind, AssertUnwindSafe};

use windows::core::{implement, Result, PCWSTR};
use windows::Win32::Devices::FunctionDiscovery::{PKEY_DeviceInterface_FriendlyName, PKEY_Device_FriendlyName};
use windows::Win32::Foundation::{E_UNEXPECTED, PROPERTYKEY};
use windows::Win32::Media::Audio::{
    EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient, IMMNotificationClient_Impl, DEVICE_STATE,
    DEVICE_STATE_ACTIVE,
};

pub enum EndpointChange {
    Changed,
    /// Remember a disconnect even if the same id is active again by the next scan.
    Unavailable(String),
}

/// Keep this on the registering thread until notifications are no longer needed.
pub struct EndpointNotifications {
    enumerator: IMMDeviceEnumerator,
    client: IMMNotificationClient,
}

impl EndpointNotifications {
    /// `notify` runs on a Windows callback thread. It must not block or call Core Audio.
    pub fn register(notify: impl Fn(EndpointChange) + Send + Sync + 'static) -> crate::Result<Self> {
        let enumerator = crate::enumerator()?;
        let client: IMMNotificationClient = Client { notify: Box::new(notify) }.into();
        unsafe { enumerator.RegisterEndpointNotificationCallback(&client)? };
        Ok(Self { enumerator, client })
    }
}

impl Drop for EndpointNotifications {
    fn drop(&mut self) {
        // Registration doesn't AddRef the client. Unregister on the same
        // enumerator while both COM objects are still alive.
        let _ = unsafe { self.enumerator.UnregisterEndpointNotificationCallback(&self.client) };
    }
}

#[implement(IMMNotificationClient)]
struct Client {
    notify: Box<dyn Fn(EndpointChange) + Send + Sync>,
}

impl Client_Impl {
    fn signal(&self, unavailable: Option<&PCWSTR>) -> Result<()> {
        // No borrowed pointers or unwinding across the COM boundary.
        catch_unwind(AssertUnwindSafe(|| {
            let id = unavailable.filter(|id| !id.is_null()).and_then(|id| unsafe { id.to_string().ok() });
            (self.notify)(id.map_or(EndpointChange::Changed, EndpointChange::Unavailable));
        }))
        .map_err(|_| E_UNEXPECTED.into())
    }
}

#[allow(non_snake_case)]
impl IMMNotificationClient_Impl for Client_Impl {
    fn OnDeviceStateChanged(&self, id: &PCWSTR, state: DEVICE_STATE) -> Result<()> {
        self.signal((state != DEVICE_STATE_ACTIVE).then_some(id))
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        self.signal(None)
    }

    fn OnDeviceRemoved(&self, id: &PCWSTR) -> Result<()> {
        self.signal(Some(id))
    }

    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        self.signal(None)
    }

    fn OnPropertyValueChanged(&self, _: &PCWSTR, key: &PROPERTYKEY) -> Result<()> {
        // Only the two names used to identify and display endpoints matter.
        if *key == PKEY_Device_FriendlyName || *key == PKEY_DeviceInterface_FriendlyName {
            self.signal(None)?;
        }
        Ok(())
    }
}
