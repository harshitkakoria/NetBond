use libloading::{Library, Symbol};
use log::info;
use std::ffi::OsStr;
use std::fs;
use std::net::Ipv4Addr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows_sys::Win32::Foundation::HANDLE;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

pub type WintunAdapterHandle = *mut std::ffi::c_void;
pub type WintunSessionHandle = *mut std::ffi::c_void;

type WintunCreateAdapterFn = unsafe extern "system" fn(
    name: *const u16,
    tunnel_type: *const u16,
    requested_guid: *const GUID,
) -> WintunAdapterHandle;

type WintunOpenAdapterFn = unsafe extern "system" fn(name: *const u16) -> WintunAdapterHandle;
type WintunCloseAdapterFn = unsafe extern "system" fn(adapter: WintunAdapterHandle);
type WintunStartSessionFn =
    unsafe extern "system" fn(adapter: WintunAdapterHandle, ring_capacity: u32) -> WintunSessionHandle;
type WintunEndSessionFn = unsafe extern "system" fn(session: WintunSessionHandle);
type WintunGetReadWaitEventFn = unsafe extern "system" fn(session: WintunSessionHandle) -> HANDLE;
type WintunReceivePacketFn = unsafe extern "system" fn(session: WintunSessionHandle, packet_size: *mut u32) -> *mut u8;
type WintunReleaseReceivePacketFn = unsafe extern "system" fn(session: WintunSessionHandle, packet: *const u8);
type WintunAllocateSendPacketFn = unsafe extern "system" fn(session: WintunSessionHandle, packet_size: u32) -> *mut u8;
type WintunSendPacketFn = unsafe extern "system" fn(session: WintunSessionHandle, packet: *const u8);

struct WintunLib {
    _lib: Library,
    create_adapter: WintunCreateAdapterFn,
    open_adapter: WintunOpenAdapterFn,
    close_adapter: WintunCloseAdapterFn,
    start_session: WintunStartSessionFn,
    end_session: WintunEndSessionFn,
    get_read_wait_event: WintunGetReadWaitEventFn,
    receive_packet: WintunReceivePacketFn,
    release_receive_packet: WintunReleaseReceivePacketFn,
    allocate_send_packet: WintunAllocateSendPacketFn,
    send_packet: WintunSendPacketFn,
}

// Embedded official Wintun DLL for x86_64
const WINTUN_BYTES_X64: &[u8] = include_bytes!("../../resources/wintun.dll");

fn extract_wintun_dll_if_needed() -> Result<PathBuf, String> {
    let mut candidate = std::env::current_exe().map_err(|e| e.to_string())?;
    candidate.pop();
    candidate.push("wintun.dll");

    if !candidate.exists() {
        let temp_dir = std::env::temp_dir();
        let temp_wintun = temp_dir.join("wintun.dll");
        if !temp_wintun.exists() {
            fs::write(&temp_wintun, WINTUN_BYTES_X64)
                .map_err(|e| format!("Failed to extract wintun.dll to temp: {}", e))?;
        }
        return Ok(temp_wintun);
    }
    Ok(candidate)
}

fn to_wide_chars(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub struct WindowsTunDevice {
    adapter_name: String,
    wintun: Arc<WintunLib>,
    adapter: WintunAdapterHandle,
    session: WintunSessionHandle,
    read_wait_event: HANDLE,
    if_index: u32,
    running: Arc<AtomicBool>,
}

unsafe impl Send for WindowsTunDevice {}
unsafe impl Sync for WindowsTunDevice {}

impl WindowsTunDevice {
    /// Create and initialize the NetBond Wintun virtual adapter
    pub fn create(
        adapter_name: &str,
        ip: Ipv4Addr,
        netmask: Ipv4Addr,
        mtu: u16,
    ) -> Result<Self, String> {
        let dll_path = extract_wintun_dll_if_needed()?;
        info!("Loading Wintun library from: {:?}", dll_path);

        let lib = unsafe {
            Library::new(&dll_path).map_err(|e| format!("Failed to load wintun.dll: {}", e))?
        };

        let (
            create_adapter,
            open_adapter,
            close_adapter,
            start_session,
            end_session,
            get_read_wait_event,
            receive_packet,
            release_receive_packet,
            allocate_send_packet,
            send_packet,
        ) = unsafe {
            let ca: Symbol<WintunCreateAdapterFn> =
                lib.get(b"WintunCreateAdapter\0").map_err(|e| e.to_string())?;
            let oa: Symbol<WintunOpenAdapterFn> =
                lib.get(b"WintunOpenAdapter\0").map_err(|e| e.to_string())?;
            let cla: Symbol<WintunCloseAdapterFn> =
                lib.get(b"WintunCloseAdapter\0").map_err(|e| e.to_string())?;
            let ss: Symbol<WintunStartSessionFn> =
                lib.get(b"WintunStartSession\0").map_err(|e| e.to_string())?;
            let es: Symbol<WintunEndSessionFn> =
                lib.get(b"WintunEndSession\0").map_err(|e| e.to_string())?;
            let rwe: Symbol<WintunGetReadWaitEventFn> =
                lib.get(b"WintunGetReadWaitEvent\0").map_err(|e| e.to_string())?;
            let rp: Symbol<WintunReceivePacketFn> =
                lib.get(b"WintunReceivePacket\0").map_err(|e| e.to_string())?;
            let rrp: Symbol<WintunReleaseReceivePacketFn> =
                lib.get(b"WintunReleaseReceivePacket\0").map_err(|e| e.to_string())?;
            let asp: Symbol<WintunAllocateSendPacketFn> =
                lib.get(b"WintunAllocateSendPacket\0").map_err(|e| e.to_string())?;
            let sp: Symbol<WintunSendPacketFn> =
                lib.get(b"WintunSendPacket\0").map_err(|e| e.to_string())?;

            (
                *ca, *oa, *cla, *ss, *es, *rwe, *rp, *rrp, *asp, *sp,
            )
        };

        let wintun_lib = WintunLib {
            _lib: lib,
            create_adapter,
            open_adapter,
            close_adapter,
            start_session,
            end_session,
            get_read_wait_event,
            receive_packet,
            release_receive_packet,
            allocate_send_packet,
            send_packet,
        };

        let wintun = Arc::new(wintun_lib);

        let wide_name = to_wide_chars(adapter_name);
        let wide_type = to_wide_chars("NetBondTunnel");

        info!("Creating Wintun adapter '{}'...", adapter_name);

        let adapter = unsafe {
            let mut h = (wintun.create_adapter)(wide_name.as_ptr(), wide_type.as_ptr(), std::ptr::null());
            if h.is_null() {
                // Adapter may already exist, try opening it
                h = (wintun.open_adapter)(wide_name.as_ptr());
            }
            if h.is_null() {
                return Err("Failed to create or open Wintun adapter (Ensure running as Administrator)".to_string());
            }
            h
        };

        // Ring capacity of 4MB for high throughput
        let ring_capacity = 0x400000;
        let session = unsafe { (wintun.start_session)(adapter, ring_capacity) };
        if session.is_null() {
            unsafe { (wintun.close_adapter)(adapter) };
            return Err("Failed to start Wintun session".to_string());
        }

        let read_wait_event = unsafe { (wintun.get_read_wait_event)(session) };

        // Configure IP, Netmask, and MTU via netsh
        info!("Configuring IP {} / {} on adapter '{}'", ip, netmask, adapter_name);
        let set_ip_cmd = format!(
            "netsh interface ipv4 set address name=\"{}\" static {} {} none",
            adapter_name, ip, netmask
        );
        let _ = Command::new("cmd").args(&["/C", &set_ip_cmd]).output();

        let set_mtu_cmd = format!(
            "netsh interface ipv4 set subinterface \"{}\" mtu={} store=active",
            adapter_name, mtu
        );
        let _ = Command::new("cmd").args(&["/C", &set_mtu_cmd]).output();

        // Set DNS to Cloudflare / Google
        let set_dns_cmd = format!(
            "netsh interface ipv4 set dns name=\"{}\" static 1.1.1.1",
            adapter_name
        );
        let _ = Command::new("cmd").args(&["/C", &set_dns_cmd]).output();

        // Retrieve Interface Index
        let if_index = get_interface_index(adapter_name).unwrap_or(1);
        info!("Wintun adapter '{}' ready with IfIndex: {}", adapter_name, if_index);

        Ok(Self {
            adapter_name: adapter_name.to_string(),
            wintun,
            adapter,
            session,
            read_wait_event,
            if_index,
            running: Arc::new(AtomicBool::new(true)),
        })
    }

    pub fn if_index(&self) -> u32 {
        self.if_index
    }

    /// Read an outbound IP packet from the Wintun ring buffer
    pub fn read_packet(&self) -> Result<Vec<u8>, String> {
        let mut packet_size: u32 = 0;
        loop {
            if !self.running.load(Ordering::Relaxed) {
                return Err("TUN device closed".to_string());
            }

            let packet_ptr = unsafe {
                (self.wintun.receive_packet)(self.session, &mut packet_size)
            };

            if !packet_ptr.is_null() && packet_size > 0 {
                let slice = unsafe { std::slice::from_raw_parts(packet_ptr, packet_size as usize) };
                let packet_vec = slice.to_vec();
                unsafe {
                    (self.wintun.release_receive_packet)(self.session, packet_ptr);
                }
                return Ok(packet_vec);
            }

            // Wait for next packet on read event
            unsafe {
                windows_sys::Win32::System::Threading::WaitForSingleObject(self.read_wait_event, 50);
            }
        }
    }

    /// Write an inbound IP packet to the Wintun ring buffer
    pub fn write_packet(&self, packet: &[u8]) -> Result<(), String> {
        if !self.running.load(Ordering::Relaxed) {
            return Err("TUN device closed".to_string());
        }

        let send_ptr = unsafe {
            (self.wintun.allocate_send_packet)(self.session, packet.len() as u32)
        };

        if send_ptr.is_null() {
            return Err("Wintun send buffer full or allocation failed".to_string());
        }

        unsafe {
            std::ptr::copy_nonoverlapping(packet.as_ptr(), send_ptr, packet.len());
            (self.wintun.send_packet)(self.session, send_ptr);
        }

        Ok(())
    }

    pub fn close(&self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

impl Drop for WindowsTunDevice {
    fn drop(&mut self) {
        info!("Closing Wintun adapter '{}'...", self.adapter_name);
        self.running.store(false, Ordering::SeqCst);
        unsafe {
            if !self.session.is_null() {
                (self.wintun.end_session)(self.session);
            }
            if !self.adapter.is_null() {
                (self.wintun.close_adapter)(self.adapter);
            }
        }
        info!("Wintun adapter closed.");
    }
}

fn get_interface_index(adapter_name: &str) -> Option<u32> {
    let output = Command::new("powershell")
        .args(&[
            "-NoProfile",
            "-Command",
            &format!("(Get-NetAdapter -Name '{}' -ErrorAction SilentlyContinue).ifIndex", adapter_name),
        ])
        .output()
        .ok()?;

    if output.status.success() {
        let str_val = String::from_utf8_lossy(&output.stdout).trim().to_string();
        str_val.parse::<u32>().ok()
    } else {
        None
    }
}
