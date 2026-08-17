use log::{error, info, warn};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

static SYSTEM_PROXY_ENABLED: AtomicBool = AtomicBool::new(false);

#[repr(C)]
struct InternetPerConnOptionW {
    dw_option: u32,
    value: InternetPerConnOptionValue,
}

#[repr(C)]
union InternetPerConnOptionValue {
    dw_value: u32,
    psz_value: *mut u16,
    ft_value: [u32; 2],
}

#[repr(C)]
struct InternetPerConnOptionListW {
    dw_size: u32,
    psz_connection: *mut u16,
    dw_option_count: u32,
    dw_option_error: u32,
    p_options: *mut InternetPerConnOptionW,
}

const INTERNET_OPTION_PER_CONNECTION_OPTION: u32 = 75;
const INTERNET_OPTION_SETTINGS_CHANGED: u32 = 39;
const INTERNET_OPTION_REFRESH: u32 = 37;

const INTERNET_PER_CONN_FLAGS: u32 = 1;
const INTERNET_PER_CONN_PROXY_SERVER: u32 = 2;
const INTERNET_PER_CONN_PROXY_BYPASS: u32 = 3;

const PROXY_TYPE_DIRECT: u32 = 0x00000001;
const PROXY_TYPE_PROXY: u32 = 0x00000002;

pub struct SystemProxyManager;

impl SystemProxyManager {
    /// Configure Windows System Proxy natively using WinINet API & Registry
    pub fn enable(port: u16) -> Result<(), String> {
        #[cfg(windows)]
        {
            info!("Enabling Windows System Proxy (127.0.0.1:{})...", port);

            // 1. Set Windows Registry keys directly
            let proxy_server = format!("127.0.0.1:{}", port);
            let proxy_override = "<local>;localhost;127.*";
            let cmd = format!(
                "Set-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings' -Name ProxyEnable -Value 1; \
                 Set-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings' -Name ProxyServer -Value '{}'; \
                 Set-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings' -Name ProxyOverride -Value '{}'",
                proxy_server, proxy_override
            );
            let _ = Command::new("powershell").args(&["-NoProfile", "-Command", &cmd]).output();

            // 2. Set WinINet native INTERNET_OPTION_PER_CONNECTION_OPTION
            unsafe {
                use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
                let hmodule = LoadLibraryA(b"wininet.dll\0".as_ptr());
                if hmodule != 0 {
                    if let Some(proc) = GetProcAddress(hmodule, b"InternetSetOptionW\0".as_ptr()) {
                        type InternetSetOptionFn = unsafe extern "system" fn(
                            *mut std::ffi::c_void,
                            u32,
                            *mut std::ffi::c_void,
                            u32,
                        ) -> i32;
                        let func: InternetSetOptionFn = std::mem::transmute(proc);

                        let mut proxy_server_wide: Vec<u16> = format!("127.0.0.1:{}\0", port).encode_utf16().collect();
                        let mut proxy_bypass_wide: Vec<u16> = "<local>;localhost;127.*\0".encode_utf16().collect();

                        let mut options = [
                            InternetPerConnOptionW {
                                dw_option: INTERNET_PER_CONN_FLAGS,
                                value: InternetPerConnOptionValue {
                                    dw_value: PROXY_TYPE_DIRECT | PROXY_TYPE_PROXY,
                                },
                            },
                            InternetPerConnOptionW {
                                dw_option: INTERNET_PER_CONN_PROXY_SERVER,
                                value: InternetPerConnOptionValue {
                                    psz_value: proxy_server_wide.as_mut_ptr(),
                                },
                            },
                            InternetPerConnOptionW {
                                dw_option: INTERNET_PER_CONN_PROXY_BYPASS,
                                value: InternetPerConnOptionValue {
                                    psz_value: proxy_bypass_wide.as_mut_ptr(),
                                },
                            },
                        ];

                        let mut list = InternetPerConnOptionListW {
                            dw_size: std::mem::size_of::<InternetPerConnOptionListW>() as u32,
                            psz_connection: std::ptr::null_mut(),
                            dw_option_count: 3,
                            dw_option_error: 0,
                            p_options: options.as_mut_ptr(),
                        };

                        func(
                            std::ptr::null_mut(),
                            INTERNET_OPTION_PER_CONNECTION_OPTION,
                            &mut list as *mut _ as *mut std::ffi::c_void,
                            std::mem::size_of::<InternetPerConnOptionListW>() as u32,
                        );

                        func(std::ptr::null_mut(), INTERNET_OPTION_SETTINGS_CHANGED, std::ptr::null_mut(), 0);
                        func(std::ptr::null_mut(), INTERNET_OPTION_REFRESH, std::ptr::null_mut(), 0);
                    }
                }
            }

            SYSTEM_PROXY_ENABLED.store(true, Ordering::SeqCst);
            info!("Windows System Proxy successfully activated for all browsers!");
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = port;
            Ok(())
        }
    }

    /// Disable Windows System Proxy and restore direct connection
    pub fn disable() {
        #[cfg(windows)]
        {
            info!("Disabling Windows System Proxy...");

            // 1. Reset Registry key
            let cmd = "Set-ItemProperty -Path 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings' -Name ProxyEnable -Value 0";
            let _ = Command::new("powershell").args(&["-NoProfile", "-Command", cmd]).output();

            // 2. Reset WinINet native option
            unsafe {
                use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
                let hmodule = LoadLibraryA(b"wininet.dll\0".as_ptr());
                if hmodule != 0 {
                    if let Some(proc) = GetProcAddress(hmodule, b"InternetSetOptionW\0".as_ptr()) {
                        type InternetSetOptionFn = unsafe extern "system" fn(
                            *mut std::ffi::c_void,
                            u32,
                            *mut std::ffi::c_void,
                            u32,
                        ) -> i32;
                        let func: InternetSetOptionFn = std::mem::transmute(proc);

                        let mut options = [InternetPerConnOptionW {
                            dw_option: INTERNET_PER_CONN_FLAGS,
                            value: InternetPerConnOptionValue {
                                dw_value: PROXY_TYPE_DIRECT,
                            },
                        }];

                        let mut list = InternetPerConnOptionListW {
                            dw_size: std::mem::size_of::<InternetPerConnOptionListW>() as u32,
                            psz_connection: std::ptr::null_mut(),
                            dw_option_count: 1,
                            dw_option_error: 0,
                            p_options: options.as_mut_ptr(),
                        };

                        func(
                            std::ptr::null_mut(),
                            INTERNET_OPTION_PER_CONNECTION_OPTION,
                            &mut list as *mut _ as *mut std::ffi::c_void,
                            std::mem::size_of::<InternetPerConnOptionListW>() as u32,
                        );

                        func(std::ptr::null_mut(), INTERNET_OPTION_SETTINGS_CHANGED, std::ptr::null_mut(), 0);
                        func(std::ptr::null_mut(), INTERNET_OPTION_REFRESH, std::ptr::null_mut(), 0);
                    }
                }
            }

            SYSTEM_PROXY_ENABLED.store(false, Ordering::SeqCst);
            info!("Windows System Proxy disabled. Direct connections restored.");
        }
    }

    pub fn is_enabled() -> bool {
        SYSTEM_PROXY_ENABLED.load(Ordering::Relaxed)
    }
}

impl Drop for SystemProxyManager {
    fn drop(&mut self) {
        Self::disable();
    }
}
