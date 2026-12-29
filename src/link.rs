//! The byte stream to a machine, with its clock. The clock belongs here so that
//! a simulated machine can run a ten-minute session in milliseconds.

use anyhow::{bail, Context, Result};
use std::io::{Read, Write};
use std::time::{Duration, Instant};

pub trait Link {
    fn write(&mut self, bytes: &[u8]) -> Result<()>;
    fn read_exact(&mut self, out: &mut [u8], timeout: Duration) -> Result<()>;
    fn now(&self) -> Duration;
    fn sleep(&mut self, time: Duration);
}

/// The port of a supported machine that is connected and switched on.
pub fn find_port() -> Option<String> {
    let ports = serialport::available_ports().ok()?;
    ports.into_iter().find(is_supported).map(|p| p.port_name)
}

fn is_supported(port: &serialport::SerialPortInfo) -> bool {
    // macOS lists each port as `tty` too, and opening that one waits for a signal.
    !port.port_name.starts_with("/dev/tty.")
        && matches!(&port.port_type, serialport::SerialPortType::UsbPort(usb)
            if (usb.vid, usb.pid) == (0x20d3, 0x0028))
}

pub struct SerialLink {
    port: Box<dyn serialport::SerialPort>,
    start: Instant,
}

impl SerialLink {
    pub fn open(path: &str) -> Result<Self> {
        let port = serialport::new(path, 115_200)
            .timeout(Duration::from_millis(100))
            .open()
            .with_context(|| {
                format!("could not open {path}; is the machine on, and is other software that uses it closed?")
            })?;
        port.clear(serialport::ClearBuffer::All)?;
        Ok(Self {
            port,
            start: Instant::now(),
        })
    }
}

impl Link for SerialLink {
    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        self.port.write_all(bytes)?;
        Ok(self.port.flush()?)
    }

    fn read_exact(&mut self, out: &mut [u8], timeout: Duration) -> Result<()> {
        let deadline = Instant::now() + timeout;
        let mut filled = 0;
        while filled < out.len() {
            match self.port.read(&mut out[filled..]) {
                Ok(n) => filled += n,
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => return Err(e).context("lost the connection to the machine"),
            }
            if filled < out.len() && Instant::now() > deadline {
                bail!("the machine did not answer within {} s", timeout.as_secs());
            }
        }
        Ok(())
    }

    fn now(&self) -> Duration {
        self.start.elapsed()
    }

    fn sleep(&mut self, time: Duration) {
        std::thread::sleep(time);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serialport::{SerialPortInfo, SerialPortType, UsbPortInfo};

    #[test]
    fn only_the_port_of_a_supported_machine_is_used() {
        let port = |name: &str, vid, pid| {
            let usb = UsbPortInfo {
                vid,
                pid,
                serial_number: None,
                manufacturer: None,
                product: None,
            };
            SerialPortInfo {
                port_name: name.into(),
                port_type: SerialPortType::UsbPort(usb),
            }
        };
        assert!(is_supported(&port("/dev/cu.usbmodem1", 0x20d3, 0x0028)));
        assert!(!is_supported(&port("/dev/tty.usbmodem1", 0x20d3, 0x0028)));
        assert!(!is_supported(&port("/dev/cu.usbmodem2", 0x2341, 0x0043)));
    }
}
