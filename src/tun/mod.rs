pub mod linux;
pub mod windows;

use std::net::Ipv4Addr;

#[cfg(windows)]
pub use windows::WindowsTunDevice as TunDevice;

#[cfg(not(windows))]
pub use linux::LinuxTunDevice as TunDevice;

pub fn create_tun_device(
    adapter_name: &str,
    ip: Ipv4Addr,
    netmask: Ipv4Addr,
    mtu: u16,
) -> Result<TunDevice, String> {
    TunDevice::create(adapter_name, ip, netmask, mtu)
}
