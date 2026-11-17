//! Windows DPAPI（crypt32.dll）最小 FFI：把应用密码加密为绑定当前系统用户的密文。
//! Windows DPAPI 加解密（crypt32 最小 FFI）。

use base64::Engine;

#[repr(C)]
struct CryptBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

#[cfg(windows)]
#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(
        data_in: *const CryptBlob,
        name: *const u16,
        optional_entropy: *const core::ffi::c_void,
        reserved: *const core::ffi::c_void,
        prompt: *const core::ffi::c_void,
        flags: u32,
        data_out: *mut CryptBlob,
    ) -> i32;
    fn CryptUnprotectData(
        data_in: *const CryptBlob,
        name: *mut *mut u16,
        optional_entropy: *const core::ffi::c_void,
        reserved: *const core::ffi::c_void,
        prompt: *const core::ffi::c_void,
        flags: u32,
        data_out: *mut CryptBlob,
    ) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(memory: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
}

fn wide(description: &str) -> Vec<u16> {
    description
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect()
}

/// 加密并返回可放进 JSON 的 base64 文本；非 Windows 平台不可用。
pub fn protect(data: &[u8]) -> Result<String, String> {
    #[cfg(not(windows))]
    {
        let _ = data;
        Err("DPAPI is only available on Windows".to_string())
    }
    #[cfg(windows)]
    unsafe {
        let mut buffer = data.to_vec();
        let input = CryptBlob {
            cb_data: buffer.len() as u32,
            pb_data: buffer.as_mut_ptr(),
        };
        let mut output = CryptBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };
        let name = wide("tianting mail app password");
        let ok = CryptProtectData(
            &input,
            name.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        );
        if ok == 0 {
            return Err("CryptProtectData failed".to_string());
        }
        let encrypted =
            std::slice::from_raw_parts(output.pb_data, output.cb_data as usize).to_vec();
        LocalFree(output.pb_data.cast());
        Ok(base64::engine::general_purpose::STANDARD.encode(encrypted))
    }
}

/// 解密 base64 密文；密文必须由同一系统用户的 protect 生成。
pub fn unprotect(text: &str) -> Result<Vec<u8>, String> {
    #[cfg(not(windows))]
    {
        let _ = text;
        Err("DPAPI is only available on Windows".to_string())
    }
    #[cfg(windows)]
    unsafe {
        let encrypted = base64::engine::general_purpose::STANDARD
            .decode(text)
            .map_err(|e| format!("base64: {e}"))?;
        let input = CryptBlob {
            cb_data: encrypted.len() as u32,
            pb_data: encrypted.as_ptr() as *mut u8,
        };
        let mut output = CryptBlob {
            cb_data: 0,
            pb_data: std::ptr::null_mut(),
        };
        let ok = CryptUnprotectData(
            &input,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut output,
        );
        if ok == 0 {
            return Err("CryptUnprotectData failed".to_string());
        }
        let plain = std::slice::from_raw_parts(output.pb_data, output.cb_data as usize).to_vec();
        LocalFree(output.pb_data.cast());
        Ok(plain)
    }
}
