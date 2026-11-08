//! The `serialport` transport and the port listing.

use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use serialport::{SerialPort, SerialPortInfo, SerialPortType};

use crate::classify::{classify, ClassifiedPort};
use crate::link::{FlowControl, Link, Parity};
use crate::transport::{Transport, TransportError};

/// A serial port opened with the settings of a [`Link`].
pub struct SerialTransport {
    port: Option<Box<dyn SerialPort>>,
    opened: Instant,
}

fn io_error(e: &io::Error) -> TransportError {
    match e.kind() {
        io::ErrorKind::BrokenPipe
        | io::ErrorKind::NotConnected
        | io::ErrorKind::UnexpectedEof
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::NotFound => TransportError::Gone(e.to_string()),
        _ => TransportError::Io(e.to_string()),
    }
}

fn port_error(e: &serialport::Error) -> TransportError {
    match e.kind() {
        serialport::ErrorKind::NoDevice => TransportError::Gone(e.to_string()),
        _ => TransportError::Io(e.to_string()),
    }
}

impl SerialTransport {
    /// Open `name` (the caller names the port; nothing is picked here) at `baud` with the data bits, parity, stop bits
    /// and flow control of `link`. When the spec says DTR and RTS are set high after open, they are.
    pub fn open(name: &str, link: &Link, baud: u32) -> Result<SerialTransport, TransportError> {
        let data_bits = match link.data_bits {
            5 => serialport::DataBits::Five,
            6 => serialport::DataBits::Six,
            7 => serialport::DataBits::Seven,
            _ => serialport::DataBits::Eight,
        };
        let parity = match link.parity {
            Parity::None => serialport::Parity::None,
            Parity::Even => serialport::Parity::Even,
            Parity::Odd => serialport::Parity::Odd,
        };
        let stop_bits = if link.stop_bits == 2 {
            serialport::StopBits::Two
        } else {
            serialport::StopBits::One
        };
        let flow = match link.flow_control {
            FlowControl::None => serialport::FlowControl::None,
            FlowControl::Software => serialport::FlowControl::Software,
            FlowControl::Hardware => serialport::FlowControl::Hardware,
        };
        let mut port = serialport::new(name, baud)
            .data_bits(data_bits)
            .parity(parity)
            .stop_bits(stop_bits)
            .flow_control(flow)
            .timeout(Duration::from_millis(100))
            .open()
            .map_err(|e| port_error(&e))?;
        if link.assert_dtr_rts {
            port.write_data_terminal_ready(true)
                .map_err(|e| port_error(&e))?;
            port.write_request_to_send(true)
                .map_err(|e| port_error(&e))?;
        }
        Ok(SerialTransport {
            port: Some(port),
            opened: Instant::now(),
        })
    }

    fn port(&mut self) -> Result<&mut Box<dyn SerialPort>, TransportError> {
        self.port
            .as_mut()
            .ok_or_else(|| TransportError::Io("the port is closed".to_owned()))
    }
}

impl Transport for SerialTransport {
    fn write_all(&mut self, bytes: &[u8]) -> Result<(), TransportError> {
        let port = self.port()?;
        port.write_all(bytes).map_err(|e| io_error(&e))?;
        port.flush().map_err(|e| io_error(&e))
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, TransportError> {
        let port = self.port()?;
        port.set_timeout(timeout).map_err(|e| port_error(&e))?;
        match port.read(buf) {
            Ok(n) => Ok(n),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(0),
            Err(e) => Err(io_error(&e)),
        }
    }

    fn set_baud(&mut self, baud: u32) -> Result<(), TransportError> {
        self.port()?.set_baud_rate(baud).map_err(|e| port_error(&e))
    }

    fn now(&self) -> Duration {
        self.opened.elapsed()
    }

    fn close(&mut self) {
        self.port = None;
    }
}

// ---- listing -------------------------------------------------------------------------------------------------------

pub use jayt_core::ports::PortInfo;

/// Describe one port; `links` are the radios' link descriptions to match the USB ids against.
pub fn describe_port(info: &SerialPortInfo, links: &[Link]) -> PortInfo {
    let (kind, vid, pid, manufacturer, product, interface) = match &info.port_type {
        SerialPortType::UsbPort(u) => (
            "usb",
            Some(u.vid),
            Some(u.pid),
            u.manufacturer.clone(),
            u.product.clone(),
            u.interface,
        ),
        SerialPortType::PciPort => ("pci", None, None, None, None, None),
        SerialPortType::BluetoothPort => ("bluetooth", None, None, None, None, None),
        SerialPortType::Unknown => ("unknown", None, None, None, None, None),
    };
    let radios = jayt_core::ports::radios_of(links, vid, pid);
    PortInfo {
        name: info.port_name.clone(),
        kind,
        vid,
        pid,
        manufacturer,
        product,
        interface,
        radios,
    }
}

/// The serial ports the operating system lists, sorted by name, each with the verdict of [`classify`]: can it be a
/// radio's programming port? Opens nothing. On macOS only the `/dev/cu.*` device of a pair is listed.
pub fn list_classified() -> Result<Vec<ClassifiedPort>, TransportError> {
    Ok(classify(list_ports()?, &jayt_core::ports::all_links()))
}

/// The serial ports the operating system lists, sorted by name. Opens nothing.
pub fn list_ports() -> Result<Vec<PortInfo>, TransportError> {
    let infos = serialport::available_ports().map_err(|e| port_error(&e))?;
    let links = jayt_core::ports::all_links();
    let mut ports: Vec<PortInfo> = infos.iter().map(|i| describe_port(i, &links)).collect();
    ports.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(ports)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::Radio;
    use serialport::UsbPortInfo;

    fn usb(name: &str, vid: u16, pid: u16) -> SerialPortInfo {
        SerialPortInfo {
            port_name: name.to_owned(),
            port_type: SerialPortType::UsbPort(UsbPortInfo {
                vid,
                pid,
                serial_number: Some("0001".into()),
                manufacturer: Some("Maker".into()),
                product: Some("Bridge".into()),
                interface: Some(1),
            }),
        }
    }

    #[test]
    fn describes_every_kind_of_port() {
        let links: Vec<Link> = Radio::ALL
            .into_iter()
            .map(|r| Link::for_radio(r).unwrap())
            .collect();
        let p = describe_port(&usb("a", 0x10c4, 0xea70), &links);
        assert_eq!(
            (p.kind, p.vid, p.pid, p.radios.clone()),
            ("usb", Some(0x10c4), Some(0xea70), vec!["ftx1"])
        );
        assert_eq!(p.description(), "Maker Bridge");
        assert_eq!(p.interface, Some(1));
        let p = describe_port(&usb("b", 0x26aa, 0x002d), &links);
        assert_eq!(p.radios, vec!["ft3185"]);
        let p = describe_port(&usb("c", 1, 2), &links);
        assert!(p.radios.is_empty());
        for (t, kind) in [
            (SerialPortType::PciPort, "pci"),
            (SerialPortType::BluetoothPort, "bluetooth"),
            (SerialPortType::Unknown, "unknown"),
        ] {
            let p = describe_port(
                &SerialPortInfo {
                    port_name: "x".into(),
                    port_type: t,
                },
                &links,
            );
            assert_eq!(
                (p.kind, p.vid, p.description()),
                (kind, None, String::new())
            );
        }
    }

    #[test]
    fn io_errors_map_to_gone_or_io() {
        for kind in [
            io::ErrorKind::BrokenPipe,
            io::ErrorKind::NotConnected,
            io::ErrorKind::NotFound,
        ] {
            assert!(matches!(
                io_error(&io::Error::new(kind, "x")),
                TransportError::Gone(_)
            ));
        }
        assert!(matches!(
            io_error(&io::Error::other("x")),
            TransportError::Io(_)
        ));
        let gone = serialport::Error::new(serialport::ErrorKind::NoDevice, "x");
        assert!(matches!(port_error(&gone), TransportError::Gone(_)));
        let other = serialport::Error::new(serialport::ErrorKind::InvalidInput, "x");
        assert!(matches!(port_error(&other), TransportError::Io(_)));
    }

    #[test]
    fn a_port_that_does_not_exist_does_not_open() {
        let link = Link::for_radio(Radio::Ftx1).unwrap();
        let name = if cfg!(windows) {
            "COM9999"
        } else {
            "/dev/jayt-no-such-port"
        };
        assert!(SerialTransport::open(name, &link, 38400).is_err());
    }

    #[test]
    fn list_classified_runs_and_agrees_with_the_listing() {
        let classified = list_classified().unwrap_or_default();
        assert!(classified
            .windows(2)
            .all(|w| w[0].port.name <= w[1].port.name));
        // every classified port is one the plain listing has
        let plain = list_ports().unwrap_or_default();
        assert!(classified.iter().all(|c| plain.contains(&c.port)));
    }

    #[test]
    fn list_ports_runs_and_is_sorted() {
        // opens nothing; whatever this computer lists, the result is sorted by name
        let ports = list_ports().unwrap_or_default();
        assert!(ports.windows(2).all(|w| w[0].name <= w[1].name));
    }
}
