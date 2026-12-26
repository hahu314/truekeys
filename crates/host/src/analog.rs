// TrueKeys：新增命名管道接收模块
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use crate::win::Lazy;
use alloc::vec::Vec;

const PIPE_PATH: &str = r"\\.\pipe\truekeys-q3he-analog";

const PIPE_ACCESS_INBOUND: u32 = 0x0000_0001;
const PIPE_NOWAIT: u32 = 0x0000_0001;

const ERROR_PIPE_CONNECTED: u32 = 535;
const ERROR_PIPE_LISTENING: u32 = 536;

const INVALID_HANDLE_VALUE: usize = usize::MAX;

static CREATE_NAMED_PIPE: Lazy =
    Lazy::new("kernel32.dll", "CreateNamedPipeW");
static CONNECT_NAMED_PIPE: Lazy =
    Lazy::new("kernel32.dll", "ConnectNamedPipe");
static PEEK_NAMED_PIPE: Lazy =
    Lazy::new("kernel32.dll", "PeekNamedPipe");
static GET_LAST_ERROR: Lazy =
    Lazy::new("kernel32.dll", "GetLastError");
static READ_FILE: Lazy =
    Lazy::new("kernel32.dll", "ReadFile");
static CLOSE_HANDLE: Lazy =
    Lazy::new("kernel32.dll", "CloseHandle");

static HANDLE: AtomicUsize = AtomicUsize::new(0);
static CONNECTED: AtomicBool = AtomicBool::new(false);

static LEFT: AtomicU32 = AtomicU32::new(0);
static RIGHT: AtomicU32 = AtomicU32::new(0);
static LAST_RECEIVED_MS: AtomicU32 = AtomicU32::new(0);

fn close_pipe() {
    CONNECTED.store(false, Ordering::Release);

    let handle = HANDLE.swap(0, Ordering::AcqRel);

    if handle != 0 {
        let close = CLOSE_HANDLE.get();

        if close != 0 {
            unsafe {
                core::mem::transmute::<
                    usize,
                    extern "system" fn(usize) -> i32
                >(close)(handle);
            }
        }
    }
}

fn create_pipe() -> usize {
    let create = CREATE_NAMED_PIPE.get();

    if create == 0 {
        return 0;
    }

    let name: Vec<u16> = PIPE_PATH
        .encode_utf16()
        .chain(core::iter::once(0))
        .collect();

    unsafe {
        let f: extern "system" fn(
            *const u16,
            u32,
            u32,
            u32,
            u32,
            u32,
            u32,
            usize,
        ) -> usize = core::mem::transmute(create);

        let handle = f(
            name.as_ptr(),
            PIPE_ACCESS_INBOUND,
            PIPE_NOWAIT,
            1,
            8,
            8,
            0,
            0,
        );

        if handle == INVALID_HANDLE_VALUE || handle == 0 {
            0
        } else {
            handle
        }
    }
}

/// 每帧调用：建立管道连接，并尽可能读取一组 W/S 数据。
pub fn poll() {
    let mut handle = HANDLE.load(Ordering::Acquire);

    if handle == 0 {
        handle = create_pipe();

        if handle == 0 {
            return;
        }

        HANDLE.store(handle, Ordering::Release);
    }

    // 等待辅助程序连接。
    if !CONNECTED.load(Ordering::Acquire) {
        let connect = CONNECT_NAMED_PIPE.get();
        let get_error = GET_LAST_ERROR.get();

        if connect == 0 || get_error == 0 {
            close_pipe();
            return;
        }

        let ok = unsafe {
            core::mem::transmute::<
                usize,
                extern "system" fn(usize, usize) -> i32
            >(connect)(handle, 0)
        };

        if ok == 0 {
            let error = unsafe {
                core::mem::transmute::<
                    usize,
                    extern "system" fn() -> u32
                >(get_error)()
            };

            if error == ERROR_PIPE_LISTENING {
                return;
            }

            if error != ERROR_PIPE_CONNECTED {
                close_pipe();
                return;
            }
        }

        CONNECTED.store(true, Ordering::Release);
    }

    // 检查是否有完整的 8 字节数据。
    let peek = PEEK_NAMED_PIPE.get();

    if peek == 0 {
        close_pipe();
        return;
    }

    let mut available = 0u32;

    let ok = unsafe {
        core::mem::transmute::<
            usize,
            extern "system" fn(
                usize,
                *mut u8,
                u32,
                *mut u32,
                *mut u32,
                *mut u32,
            ) -> i32
        >(peek)(
            handle,
            core::ptr::null_mut(),
            0,
            core::ptr::null_mut(),
            &mut available,
            core::ptr::null_mut(),
        )
    };

    if ok == 0 {
        close_pipe();
        return;
    }

    if available < 8 {
        return;
    }

    // 读取 LT、RT 两个 f32。
    let read = READ_FILE.get();

    if read == 0 {
        close_pipe();
        return;
    }

    let mut data = [0u8; 8];
    let mut received = 0u32;

    let ok = unsafe {
        core::mem::transmute::<
            usize,
            extern "system" fn(
                usize,
                *mut u8,
                u32,
                *mut u32,
                usize,
            ) -> i32
        >(read)(
            handle,
            data.as_mut_ptr(),
            8,
            &mut received,
            0,
        )
    };

    if ok == 0 || received != 8 {
        close_pipe();
        return;
    }

    let left = f32::from_le_bytes([
        data[0], data[1], data[2], data[3],
    ]);

    let right = f32::from_le_bytes([
        data[4], data[5], data[6], data[7],
    ]);

    let left = if left.is_finite() {
        left.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let right = if right.is_finite() {
        right.clamp(0.0, 1.0)
    } else {
        0.0
    };

    LEFT.store(left.to_bits(), Ordering::Relaxed);
    RIGHT.store(right.to_bits(), Ordering::Relaxed);

    LAST_RECEIVED_MS.store(
        crate::sys::now_ms() as u32,
        Ordering::Release,
    );
}

// /// 返回 LT、RT。超过 200ms 没有收到数据时自动归零。
// pub fn pressure() -> (f32, f32) {
//     let now = crate::sys::now_ms() as u32;
//     let last = LAST_RECEIVED_MS.load(Ordering::Acquire);
//
//     if last == 0 || now.wrapping_sub(last) > 200 {
//         return (0.0, 0.0);
//     }
//
//     (
//         f32::from_bits(LEFT.load(Ordering::Relaxed)),
//         f32::from_bits(RIGHT.load(Ordering::Relaxed)),
//     )
// }

/// 返回 LT、RT。超过 200ms 没有收到数据时返回 None。
pub fn pressure() -> Option<(f32, f32)> {
    let now = crate::sys::now_ms() as u32;
    let last = LAST_RECEIVED_MS.load(Ordering::Acquire);

    if last == 0 || now.wrapping_sub(last) > 200 {
        return None;
    }

    Some((
        f32::from_bits(LEFT.load(Ordering::Relaxed)),
        f32::from_bits(RIGHT.load(Ordering::Relaxed)),
    ))
}
