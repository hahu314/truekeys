
use hidapi::{HidApi, HidDevice};
use std::{thread, time::Duration};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::time::Instant;

const VID: u16 = 0x3434;
const PID: u16 = 0x0B30;
const USAGE_PAGE: u16 = 0xFF60;
const USAGE: u16 = 0x61;

const CMD: u8 = 0xA9;

fn read_key(
    device: &HidDevice,
    row: u8,
    col: u8,
) -> Result<(u8, u8), String> {
    let mut request = [0u8; 33];

    request[1] = CMD;
    request[2] = 0x30;
    request[3] = row;
    request[4] = col;

    device.write(&request).map_err(|e| e.to_string())?;

    let mut buf = [0u8; 128];

    for _ in 0..8 {
        let size = device
            .read_timeout(&mut buf, 100)
            .map_err(|e| e.to_string())?;

        if size >= 7
            && buf[0] == CMD
            && buf[1] == 0x30
            && buf[3] == row
            && buf[4] == col
        {
            // 协议版本 >= 4 时，第 6 字节是原始行程值
            return Ok((buf[5], buf[6]));
        }
    }

    Err(format!("未收到 row={} col={} 的报告", row, col))
}

// Rust 辅助程序：把 W/S 数据发送到管道
const PIPE_PATH: &str = r"\\.\pipe\truekeys-q3he-analog";

fn send_analog(
    pipe: &mut Option<File>,
    last_connect: &mut Instant,
    left: f32,
    right: f32,
) {
    // 每 250ms 尝试重新连接。
    if pipe.is_none()
        && last_connect.elapsed() >= Duration::from_millis(250)
    {
        *last_connect = Instant::now();

        match OpenOptions::new()
            .write(true)
            .open(PIPE_PATH)
        {
            Ok(file) => {
                println!("已连接 TrueKeys 磁轴管道");
                *pipe = Some(file);
            }
            Err(_) => return,
        }
    }

    let mut data = [0u8; 8];

    data[0..4].copy_from_slice(&left.to_le_bytes());
    data[4..8].copy_from_slice(&right.to_le_bytes());

    if let Some(file) = pipe.as_mut() {
        if file.write_all(&data).is_err() {
            println!("TrueKeys 管道断开，准备重新连接");
            *pipe = None;
        }
    }
}
// ---

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let api = HidApi::new()?;

    let info = api.device_list()
        .find(|d| {
            d.vendor_id() == VID
                && d.product_id() == PID
                && d.usage_page() == USAGE_PAGE
                && d.usage() == USAGE
        })
        .ok_or("没有找到 Keychron Q3 HE")?;

    let device = info.open_device(&api)?;

    println!("Keychron Q3 HE 已连接");
    println!("读取模式：0x30 逐键读取");
    println!("请分别按压 W 和 S 测试。\n");


    let mut pipe: Option<File> = None;
    let mut last_connect = Instant::now()
        - Duration::from_secs(1);

    loop {
        let w = read_key(&device, 2, 2);
        let s = read_key(&device, 3, 2);

        let (left, right) = match (w, s) {
            (Ok((_, w_raw)), Ok((_, s_raw))) => {
                let w = (w_raw as f32 / 245.0).clamp(0.0, 1.0);
                let s = (s_raw as f32 / 245.0).clamp(0.0, 1.0);

                println!(
                    "W / RT: {:.3}    S / LT: {:.3}",
                    w, s
                );

                (s, w)
            }

            (w, s) => {
                println!("HID 读取失败: W={:?}, S={:?}", w, s);

                // HID 读取异常时主动发送零力度。
                (0.0, 0.0)
            }
        };

        send_analog(
            &mut pipe,
            &mut last_connect,
            left,
            right,
        );

        thread::sleep(Duration::from_millis(30));
    }

}
