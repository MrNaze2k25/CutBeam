//! Byte links: a serial port, or anything that acts like one.

use std::io::{self, ErrorKind};
use std::time::Duration;

/// Read returns `Ok(0)` when nothing came, and does not wait long.
pub trait Transport: Send {
    fn write_all(&mut self, data: &[u8]) -> io::Result<()>;
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortInfo {
    pub name: String,
    pub usb: Option<UsbId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbId {
    pub vendor: u16,
    pub product: u16,
    pub manufacturer: String,
    pub product_name: String,
}

impl PortInfo {
    pub fn description(&self) -> String {
        match &self.usb {
            Some(u) => format!(
                "{} {} ({:04X}:{:04X})",
                u.manufacturer, u.product_name, u.vendor, u.product
            )
            .trim()
            .to_owned(),
            None => String::new(),
        }
    }

    /// USB serial chips used by most laser boards.
    pub fn looks_like_a_laser(&self) -> bool {
        self.usb.as_ref().is_some_and(|u| {
            matches!(
                u.vendor,
                // WCH, Silicon Labs, FTDI, Espressif, STMicroelectronics, Arduino
                0x1A86 | 0x10C4 | 0x0403 | 0x303A | 0x0483 | 0x2341
            )
        })
    }
}

/// Serial ports of this computer, the likely lasers first.
pub fn list_ports() -> Vec<PortInfo> {
    let mut ports: Vec<PortInfo> = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| PortInfo {
            name: p.port_name,
            usb: match p.port_type {
                serialport::SerialPortType::UsbPort(u) => Some(UsbId {
                    vendor: u.vid,
                    product: u.pid,
                    manufacturer: u.manufacturer.unwrap_or_default(),
                    product_name: u.product.unwrap_or_default(),
                }),
                _ => None,
            },
        })
        .collect();
    ports.sort_by_key(|p| (!p.looks_like_a_laser(), p.name.clone()));
    ports
}

pub(crate) struct SerialTransport {
    port: Box<dyn serialport::SerialPort>,
}

impl SerialTransport {
    pub fn open(name: &str, baud_rate: u32) -> io::Result<Self> {
        let port = serialport::new(name, baud_rate)
            .timeout(Duration::from_millis(10))
            .open()?;
        Ok(Self { port })
    }
}

impl Transport for SerialTransport {
    fn write_all(&mut self, mut data: &[u8]) -> io::Result<()> {
        // The short timeout is meant for reading; insist when writing.
        let mut retries = 0;
        while !data.is_empty() {
            match self.port.write(data) {
                Ok(n) if n > 0 => {
                    data = &data[n..];
                    retries = 0;
                }
                Err(e) if !is_wait(e.kind()) => return Err(e),
                _ => {
                    retries += 1;
                    if retries > 100 {
                        return Err(ErrorKind::TimedOut.into());
                    }
                }
            }
        }
        Ok(())
    }

    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.port.read(buffer) {
            Err(e) if is_wait(e.kind()) => Ok(0),
            other => other,
        }
    }
}

fn is_wait(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
    )
}
