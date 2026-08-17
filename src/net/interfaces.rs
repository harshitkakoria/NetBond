use log::{debug, info, warn};
use socket2::{Domain, Protocol, Socket, Type};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::Arc;
use tokio::net::UdpSocket as TokioUdpSocket;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterfaceType {
    Ethernet,
    WiFi,
    Cellular,
    Other,
}

impl InterfaceType {
    pub fn display_icon(&self) -> &'static str {
        match self {
            InterfaceType::WiFi => "📶",
            InterfaceType::Ethernet => "🔌",
            InterfaceType::Cellular => "📱",
            InterfaceType::Other => "🌐",
        }
    }

    pub fn display_name(&self) -> &'static str {
        match self {
            InterfaceType::WiFi => "Wi-Fi",
            InterfaceType::Ethernet => "Ethernet",
            InterfaceType::Cellular => "Cellular / Tethering",
            InterfaceType::Other => "Network Adapter",
        }
    }
}

#[derive(Debug, Clone)]
pub struct NetworkInterface {
    pub id: u8,
    pub guid: String,
    pub name: String,
    pub description: String,
    pub interface_type: InterfaceType,
    pub ip_addr: Ipv4Addr,
    pub gateway: Option<Ipv4Addr>,
    pub if_index: u32,
    pub is_up: bool,
}

impl NetworkInterface {
    /// Create and bind a dedicated UDP socket to this interface's local IP address
    pub fn create_bound_socket(&self) -> Result<TokioUdpSocket, std::io::Error> {
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
        socket.set_nonblocking(true)?;
        
        // Increase buffer sizes for high-speed multi-megabit bonding
        let _ = socket.set_recv_buffer_size(2 * 1024 * 1024);
        let _ = socket.set_send_buffer_size(2 * 1024 * 1024);

        let bind_addr = SocketAddrV4::new(self.ip_addr, 0);
        socket.bind(&bind_addr.into())?;

        let std_socket: UdpSocket = socket.into();
        let tokio_socket = TokioUdpSocket::from_std(std_socket)?;
        info!(
            "Bound physical socket on interface '{}' ({}) to local port {}",
            self.name,
            self.ip_addr,
            tokio_socket.local_addr()?.port()
        );
        Ok(tokio_socket)
    }
}

/// Enumerate active physical network interfaces on the system
pub fn discover_physical_interfaces() -> Vec<NetworkInterface> {
    #[cfg(windows)]
    {
        discover_windows_interfaces()
    }
    #[cfg(not(windows))]
    {
        discover_fallback_interfaces()
    }
}

#[cfg(windows)]
fn discover_windows_interfaces() -> Vec<NetworkInterface> {
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    use windows_sys::Win32::NetworkManagement::Ndis::*;
    use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

    let mut results = Vec::new();
    let mut buf_len = 15000u32;
    let mut buffer: Vec<u8> = vec![0; buf_len as usize];

    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;

    let ret = unsafe {
        GetAdaptersAddresses(
            AF_INET as u32,
            flags,
            null_mut(),
            buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
            &mut buf_len,
        )
    };

    if ret != ERROR_SUCCESS {
        if ret == 111 {
            // ERROR_BUFFER_OVERFLOW
            buffer.resize(buf_len as usize, 0);
            let ret2 = unsafe {
                GetAdaptersAddresses(
                    AF_INET as u32,
                    flags,
                    null_mut(),
                    buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH,
                    &mut buf_len,
                )
            };
            if ret2 != ERROR_SUCCESS {
                warn!("GetAdaptersAddresses failed with code: {}", ret2);
                return discover_fallback_interfaces();
            }
        } else {
            warn!("GetAdaptersAddresses failed with code: {}", ret);
            return discover_fallback_interfaces();
        }
    }

    let mut curr_ptr = buffer.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    let mut id_counter = 1u8;

    while !curr_ptr.is_null() {
        let adapter = unsafe { &*curr_ptr };

        // Skip loopback and software tunnel interfaces
        let if_type = adapter.IfType;
        let is_software_loopback = if_type == IF_TYPE_SOFTWARE_LOOPBACK;
        let is_tunnel = if_type == IF_TYPE_TUNNEL;

        if !is_software_loopback && !is_tunnel {
            let friendly_name = if !adapter.FriendlyName.is_null() {
                unsafe {
                    let mut len = 0;
                    while *adapter.FriendlyName.add(len) != 0 {
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(adapter.FriendlyName, len);
                    String::from_utf16_lossy(slice)
                }
            } else {
                "Unknown Adapter".to_string()
            };

            let description = if !adapter.Description.is_null() {
                unsafe {
                    let mut len = 0;
                    while *adapter.Description.add(len) != 0 {
                        len += 1;
                    }
                    let slice = std::slice::from_raw_parts(adapter.Description, len);
                    String::from_utf16_lossy(slice)
                }
            } else {
                String::new()
            };

            let adapter_name_guid = if !adapter.AdapterName.is_null() {
                unsafe {
                    let cstr = std::ffi::CStr::from_ptr(adapter.AdapterName as *const i8);
                    cstr.to_string_lossy().to_string()
                }
            } else {
                String::new()
            };

            // Skip Wintun and virtual host-only adapters (VirtualBox, VMware, Hyper-V)
            let desc_lower = description.to_lowercase();
            let name_lower = friendly_name.to_lowercase();
            if desc_lower.contains("wintun")
                || desc_lower.contains("wireguard")
                || name_lower.contains("netbond")
                || desc_lower.contains("virtualbox")
                || desc_lower.contains("vmware")
                || desc_lower.contains("hyper-v")
                || name_lower.contains("vethernet")
            {
                curr_ptr = adapter.Next;
                continue;
            }

            // Extract IPv4 Unicast Address
            let mut ip_opt: Option<Ipv4Addr> = None;
            let mut unicast_ptr = adapter.FirstUnicastAddress;
            while !unicast_ptr.is_null() {
                let unicast = unsafe { &*unicast_ptr };
                let sock_addr_ptr = unicast.Address.lpSockaddr;
                if !sock_addr_ptr.is_null() {
                    let family = unsafe { (*sock_addr_ptr).sa_family };
                    if family == AF_INET {
                        let sin = unsafe { *(sock_addr_ptr as *const SOCKADDR_IN) };
                        let ip_u32 = unsafe { u32::from_be(sin.sin_addr.S_un.S_addr) };
                        let ip = Ipv4Addr::from(ip_u32);
                        if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() {
                            ip_opt = Some(ip);
                            break;
                        }
                    }
                }
                unicast_ptr = unicast.Next;
            }

            // Extract IPv4 Gateway Address
            let mut gw_opt: Option<Ipv4Addr> = None;
            let mut gw_ptr = adapter.FirstGatewayAddress;
            while !gw_ptr.is_null() {
                let gw = unsafe { &*gw_ptr };
                let sock_addr_ptr = gw.Address.lpSockaddr;
                if !sock_addr_ptr.is_null() {
                    let family = unsafe { (*sock_addr_ptr).sa_family };
                    if family == AF_INET {
                        let sin = unsafe { *(sock_addr_ptr as *const SOCKADDR_IN) };
                        let ip_u32 = unsafe { u32::from_be(sin.sin_addr.S_un.S_addr) };
                        let ip = Ipv4Addr::from(ip_u32);
                        if !ip.is_unspecified() {
                            gw_opt = Some(ip);
                            break;
                        }
                    }
                }
                gw_ptr = gw.Next;
            }

            let interface_type = match if_type {
                IF_TYPE_ETHERNET_CSMACD => InterfaceType::Ethernet,
                IF_TYPE_IEEE80211 => InterfaceType::WiFi,
                IF_TYPE_WWANPP | IF_TYPE_WWANPP2 => InterfaceType::Cellular,
                _ => {
                    if desc_lower.contains("wireless") || desc_lower.contains("wi-fi") || desc_lower.contains("802.11") {
                        InterfaceType::WiFi
                    } else if desc_lower.contains("cellular") || desc_lower.contains("mobile") || desc_lower.contains("modem") {
                        InterfaceType::Cellular
                    } else if desc_lower.contains("ethernet") || desc_lower.contains("lan") || desc_lower.contains("gigabit") {
                        InterfaceType::Ethernet
                    } else {
                        InterfaceType::Other
                    }
                }
            };

            let is_up = adapter.OperStatus == IfOperStatusUp;

            if let Some(ip) = ip_opt {
                results.push(NetworkInterface {
                    id: id_counter,
                    guid: adapter_name_guid,
                    name: friendly_name,
                    description,
                    interface_type,
                    ip_addr: ip,
                    gateway: gw_opt,
                    if_index: unsafe { adapter.Anonymous1.Anonymous.IfIndex },
                    is_up,
                });
                id_counter = id_counter.wrapping_add(1);
            }
        }

        curr_ptr = adapter.Next;
    }

    results
}

fn discover_fallback_interfaces() -> Vec<NetworkInterface> {
    // Fallback detection using standard UDP probe socket
    let mut list = Vec::new();
    if let Ok(socket) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("8.8.8.8:80").is_ok() {
            if let Ok(local_addr) = socket.local_addr() {
                if let std::net::IpAddr::V4(ipv4) = local_addr.ip() {
                    list.push(NetworkInterface {
                        id: 1,
                        guid: "{DEFAULT-PRIMARY-INTERFACE}".to_string(),
                        name: "Primary Internet Connection".to_string(),
                        description: "Default Physical Network Route".to_string(),
                        interface_type: InterfaceType::Ethernet,
                        ip_addr: ipv4,
                        gateway: None,
                        if_index: 1,
                        is_up: true,
                    });
                }
            }
        }
    }
    list
}
