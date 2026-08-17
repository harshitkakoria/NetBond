use log::{error, info, warn};
use std::fs::File;
use std::io::{Read, Write};
use std::net::Ipv4Addr;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[cfg(target_os = "linux")]
use std::fs::OpenOptions;
#[cfg(target_os = "linux")]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(target_os = "linux")]
use std::os::unix::io::{AsRawFd, FromRawFd, RawFd};

pub struct LinuxTunDevice {
    name: String,
    #[cfg(target_os = "linux")]
    file: File,
    running: Arc<AtomicBool>,
}

impl LinuxTunDevice {
    pub fn create(
        tun_name: &str,
        ip: Ipv4Addr,
        netmask: Ipv4Addr,
        mtu: u16,
    ) -> Result<Self, String> {
        #[cfg(target_os = "linux")]
        {
            const TUNSETIFF: u64 = 0x400454ca;
            const IFF_TUN: i16 = 0x0001;
            const IFF_NO_PI: i16 = 0x1000;

            #[repr(C)]
            struct IfReq {
                ifr_name: [u8; 16],
                ifr_flags: i16,
                _padding: [u8; 22],
            }

            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/net/tun")
                .map_err(|e| format!("Failed to open /dev/net/tun: {}", e))?;

            let mut req = IfReq {
                ifr_name: [0; 16],
                ifr_flags: IFF_TUN | IFF_NO_PI,
                _padding: [0; 22],
            };

            let name_bytes = tun_name.as_bytes();
            let copy_len = std::cmp::min(name_bytes.len(), 15);
            req.ifr_name[..copy_len].copy_from_slice(&name_bytes[..copy_len]);

            let fd = file.as_raw_fd();
            let res = unsafe { libc::ioctl(fd, TUNSETIFF, &mut req) };
            if res < 0 {
                return Err(format!("ioctl TUNSETIFF failed on {}", tun_name));
            }

            // Configure IP and MTU via ip command
            info!("Configuring Linux interface {} with IP {} and MTU {}", tun_name, ip, mtu);

            let prefix_len = netmask_to_cidr(netmask);
            let cidr = format!("{}/{}", ip, prefix_len);

            let _ = Command::new("ip")
                .args(&["addr", "add", &cidr, "dev", tun_name])
                .output();

            let _ = Command::new("ip")
                .args(&["link", "set", "dev", tun_name, "mtu", &mtu.to_string(), "up"])
                .output();

            Ok(Self {
                name: tun_name.to_string(),
                file,
                running: Arc::new(AtomicBool::new(true)),
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (tun_name, ip, netmask, mtu);
            Err("Linux TUN is only supported on Linux OS".to_string())
        }
    }

    pub fn read_packet(&mut self) -> Result<Vec<u8>, String> {
        #[cfg(target_os = "linux")]
        {
            let mut buf = vec![0u8; 2048];
            let n = self
                .file
                .read(&mut buf)
                .map_err(|e| format!("Failed reading Linux TUN: {}", e))?;
            buf.truncate(n);
            Ok(buf)
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err("Linux TUN is only supported on Linux OS".to_string())
        }
    }

    pub fn write_packet(&mut self, packet: &[u8]) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            self.file
                .write_all(packet)
                .map_err(|e| format!("Failed writing Linux TUN: {}", e))?;
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = packet;
            Err("Linux TUN is only supported on Linux OS".to_string())
        }
    }
}

#[cfg(target_os = "linux")]
fn netmask_to_cidr(mask: Ipv4Addr) -> u32 {
    u32::from_be_bytes(mask.octets()).count_ones()
}
