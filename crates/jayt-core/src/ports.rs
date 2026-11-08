//! Which of the computer's serial ports can be a radio's programming port (owner request 2026-11-08: `jayt ports` and
//! `jayt identify` must not offer ports that cannot work).
//!
//! One pure function, [`classify`], turns the enumerated ports into [`ClassifiedPort`]s using only the `link.transport`
//! sections of the protocol dictionaries (vendor and product id, USB interface numbers, the `programming` flag of each
//! port); there is no constant here. A USB id is shared by every device with the same bridge chip, so a match is a
//! *candidate*, never proof: only the identify reads show which radio answers.

use crate::link::{Link, LinkPort, Radio};

/// One serial port of a computer, as the operating system describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortInfo {
    pub name: String,
    /// `usb`, `pci`, `bluetooth` or `unknown`.
    pub kind: &'static str,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    /// The USB interface number the OS reports (not every OS does).
    pub interface: Option<u8>,
    /// Radios whose USB bridge has this vendor and product id (informational: a port is never chosen for the user,
    /// and a radio with two ports shows both).
    pub radios: Vec<&'static str>,
}

impl PortInfo {
    /// `Silicon Labs CP2105 ...`: manufacturer and product, as far as known.
    pub fn description(&self) -> String {
        [self.manufacturer.as_deref(), self.product.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// The links of both radios, from the embedded spec: what ports are matched against.
pub fn all_links() -> Vec<Link> {
    Radio::ALL
        .into_iter()
        .filter_map(|r| Link::for_radio(r).ok())
        .collect()
}

/// Radios whose USB bridge has this vendor and product id.
pub fn radios_of(links: &[Link], vid: Option<u16>, pid: Option<u16>) -> Vec<&'static str> {
    links
        .iter()
        .filter(|l| Some(l.vid) == vid && Some(l.pid) == pid)
        .map(|l| l.radio.key())
        .collect()
}

/// What a port is good for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortClass {
    /// The USB id matches a radio and, where the OS reports the USB interface, it is a programming port.
    Candidate,
    /// The USB id matches a radio but the OS reports no interface number: still offered, with a note.
    InterfaceUnknown,
    /// The USB id matches a radio, the interface is not a programming port (FTX-1 CAT-2).
    NotProgramming,
    /// No radio has this USB id (or it is no USB port).
    Other,
}

impl PortClass {
    pub fn key(self) -> &'static str {
        match self {
            PortClass::Candidate => "candidate",
            PortClass::InterfaceUnknown => "interface_unknown",
            PortClass::NotProgramming => "not_programming",
            PortClass::Other => "other",
        }
    }

    /// Offered to the user by default and probed by `identify`.
    pub fn is_offered(self) -> bool {
        matches!(self, PortClass::Candidate | PortClass::InterfaceUnknown)
    }
}

/// A port with the verdict about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassifiedPort {
    pub port: PortInfo,
    pub class: PortClass,
    /// The radio whose USB id the port has.
    pub radio: Option<Radio>,
    /// The name of that radio in the dictionary (`FTX-1`).
    pub radio_name: Option<String>,
    /// The port of the radio, when the interface number tells which (`CAT-1 Enhanced`).
    pub role: Option<String>,
    /// One line: why the port is or is not usable.
    pub reason: String,
}

impl ClassifiedPort {
    /// `FTX-1 CAT-1 Enhanced, programming port`; `FTX-1, CAT-1 or CAT-2 (...)` when the interface is unknown.
    pub fn role_text(&self) -> Option<String> {
        let radio = self.radio_name.as_deref()?;
        Some(match (&self.role, self.class) {
            (Some(r), PortClass::Candidate) => format!("{radio} {r}, programming port"),
            (Some(r), _) => format!("{radio} {r}, not a programming port"),
            (None, PortClass::InterfaceUnknown) => {
                format!("{radio}, CAT-1 or CAT-2 (the OS gives no USB interface number)")
            }
            (None, _) => radio.to_owned(),
        })
    }
}

/// `/dev/tty.X` has a twin `/dev/cu.X` on macOS; opening the tty one blocks on carrier detect, so only the `cu` one is
/// listed. A `tty.` name without a `cu.` twin is kept (nothing else would reach the device).
pub fn drop_macos_tty_twins(names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|n| {
            n.strip_prefix("/dev/tty.")
                .is_none_or(|rest| !names.contains(&format!("/dev/cu.{rest}")))
        })
        .cloned()
        .collect()
}

fn classify_one(port: PortInfo, links: &[Link]) -> ClassifiedPort {
    let link = match (port.vid, port.pid) {
        (Some(v), Some(p)) => links.iter().find(|l| l.vid == v && l.pid == p),
        _ => None,
    };
    let Some(link) = link else {
        let reason = match (port.vid, port.pid) {
            (Some(v), Some(p)) => format!("USB id {v:04x}:{p:04x} belongs to no supported radio"),
            _ => format!("not a USB serial port ({}), no radio's USB id", port.kind),
        };
        return ClassifiedPort {
            port,
            class: PortClass::Other,
            radio: None,
            radio_name: None,
            role: None,
            reason,
        };
    };
    let ids = format!("{:04x}:{:04x}", link.vid, link.pid);
    let name = link.radio_name.clone();
    let make = |port: PortInfo, class, role: Option<&LinkPort>, reason: String| ClassifiedPort {
        port,
        class,
        radio: Some(link.radio),
        radio_name: Some(name.clone()),
        role: role.map(|r| r.name.clone()),
        reason,
    };
    let numbered = link.ports.iter().any(|p| p.usb_interface.is_some());
    match (port.interface, numbered) {
        (Some(i), true) => match link.ports.iter().find(|p| p.usb_interface == Some(i)) {
            Some(p) if p.programming => {
                let reason = format!(
                    "USB id {ids} matches the {name}; interface {i} is its {}, a programming port (the id is shared by other devices with the same chip, so this is a candidate, not proof)",
                    p.name
                );
                make(port, PortClass::Candidate, Some(p), reason)
            }
            Some(p) => {
                let reason = format!(
                    "USB id {ids} matches the {name}, but interface {i} is its {}, which is not a programming port",
                    p.name
                );
                make(port, PortClass::NotProgramming, Some(p), reason)
            }
            None => {
                let reason = format!(
                    "USB id {ids} matches the {name}, but interface {i} is none of its programming ports"
                );
                make(port, PortClass::NotProgramming, None, reason)
            }
        },
        (None, true) => {
            let reason = format!(
                "USB id {ids} matches the {name}, but the OS reports no USB interface number, so CAT-1 (programming) cannot be told from CAT-2; offered as a candidate"
            );
            make(port, PortClass::InterfaceUnknown, None, reason)
        }
        // the bridge has no interface numbering in the spec (one port): nothing to tell apart
        (_, false) => {
            let only = link.ports.iter().find(|p| p.programming);
            let what = only.map_or("its programming port".to_owned(), |p| {
                format!("its {} port, a programming port", p.key)
            });
            let reason = format!("USB id {ids} matches the {name}; this is {what}");
            let mut c = make(port, PortClass::Candidate, only, reason);
            c.role = only.map(|p| p.key.clone());
            c
        }
    }
}

/// Classify `ports` against the radios' `links`, in the order given.
pub fn classify(ports: Vec<PortInfo>, links: &[Link]) -> Vec<ClassifiedPort> {
    let names: Vec<String> = ports.iter().map(|p| p.name.clone()).collect();
    let kept = drop_macos_tty_twins(&names);
    ports
        .into_iter()
        .filter(|p| kept.contains(&p.name))
        .map(|p| classify_one(p, links))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links() -> Vec<Link> {
        Radio::ALL
            .into_iter()
            .map(|r| Link::for_radio(r).unwrap())
            .collect()
    }

    fn usb(name: &str, vid: u16, pid: u16, interface: Option<u8>) -> PortInfo {
        PortInfo {
            name: name.to_owned(),
            kind: "usb",
            vid: Some(vid),
            pid: Some(pid),
            manufacturer: Some("Silicon Labs".into()),
            product: Some("CP2105 Dual USB to UART Bridge".into()),
            interface,
            radios: vec![],
        }
    }

    fn other(name: &str, kind: &'static str) -> PortInfo {
        PortInfo {
            name: name.to_owned(),
            kind,
            vid: None,
            pid: None,
            manufacturer: None,
            product: None,
            interface: None,
            radios: vec![],
        }
    }

    fn classes(ports: Vec<PortInfo>) -> Vec<(String, PortClass)> {
        classify(ports, &links())
            .into_iter()
            .map(|c| (c.port.name, c.class))
            .collect()
    }

    fn pair(a: &str, b: PortClass) -> (String, PortClass) {
        (a.to_owned(), b)
    }

    #[test]
    fn macos_lists_the_callout_device_only() {
        let ports = vec![
            usb("/dev/cu.SLAB_USBtoUART", 0x10c4, 0xea70, Some(0)),
            usb("/dev/tty.SLAB_USBtoUART", 0x10c4, 0xea70, Some(0)),
            usb("/dev/cu.SLAB_USBtoUART3", 0x10c4, 0xea70, Some(1)),
            usb("/dev/tty.SLAB_USBtoUART3", 0x10c4, 0xea70, Some(1)),
            other("/dev/cu.Bluetooth-Incoming-Port", "bluetooth"),
            other("/dev/tty.Bluetooth-Incoming-Port", "bluetooth"),
            // a tty. device without a cu. twin stays
            other("/dev/tty.lonely", "unknown"),
        ];
        assert_eq!(
            classes(ports),
            [
                pair("/dev/cu.SLAB_USBtoUART", PortClass::Candidate),
                pair("/dev/cu.SLAB_USBtoUART3", PortClass::NotProgramming),
                pair("/dev/cu.Bluetooth-Incoming-Port", PortClass::Other),
                pair("/dev/tty.lonely", PortClass::Other),
            ]
        );
    }

    #[test]
    fn linux_names_are_kept() {
        let ports = vec![
            usb("/dev/ttyUSB0", 0x10c4, 0xea70, Some(0)),
            usb("/dev/ttyUSB1", 0x10c4, 0xea70, Some(1)),
            usb("/dev/ttyACM0", 0x26aa, 0x002d, Some(0)),
            other("/dev/ttyS0", "pci"),
        ];
        assert_eq!(
            classes(ports),
            [
                pair("/dev/ttyUSB0", PortClass::Candidate),
                pair("/dev/ttyUSB1", PortClass::NotProgramming),
                pair("/dev/ttyACM0", PortClass::Candidate),
                pair("/dev/ttyS0", PortClass::Other),
            ]
        );
    }

    #[test]
    fn windows_names_are_kept() {
        let ports = vec![
            usb("COM3", 0x10c4, 0xea70, Some(0)),
            usb("COM4", 0x10c4, 0xea70, Some(1)),
            usb("COM5", 0x26aa, 0x002d, None),
            usb("COM6", 0x0403, 0x6001, Some(0)),
            other("COM1", "pci"),
        ];
        assert_eq!(
            classes(ports),
            [
                pair("COM3", PortClass::Candidate),
                pair("COM4", PortClass::NotProgramming),
                pair("COM5", PortClass::Candidate),
                pair("COM6", PortClass::Other),
                pair("COM1", PortClass::Other),
            ]
        );
    }

    #[test]
    fn a_missing_interface_number_is_a_candidate_with_a_note() {
        let c = classify(vec![usb("COM3", 0x10c4, 0xea70, None)], &links());
        assert_eq!(c[0].class, PortClass::InterfaceUnknown);
        assert!(c[0].class.is_offered());
        assert!(c[0].reason.contains("no USB interface number"));
        assert_eq!(c[0].radio, Some(Radio::Ftx1));
        assert!(c[0]
            .role_text()
            .unwrap()
            .starts_with("FTX-1, CAT-1 or CAT-2"));
    }

    #[test]
    fn an_interface_the_spec_does_not_know_is_not_a_programming_port() {
        let c = classify(vec![usb("COM3", 0x10c4, 0xea70, Some(7))], &links());
        assert_eq!(c[0].class, PortClass::NotProgramming);
        assert_eq!(c[0].role, None);
        assert!(c[0].reason.contains("interface 7"));
        assert_eq!(c[0].role_text().unwrap(), "FTX-1");
    }

    #[test]
    fn the_ft3185_clone_port_is_a_candidate_with_or_without_an_interface() {
        for i in [None, Some(0), Some(1)] {
            let c = classify(vec![usb("P", 0x26aa, 0x002d, i)], &links());
            assert_eq!(c[0].class, PortClass::Candidate, "{i:?}");
            assert_eq!(c[0].radio, Some(Radio::Ft3185));
            assert!(c[0].role_text().unwrap().ends_with("programming port"));
        }
    }

    #[test]
    fn roles_and_reasons_name_the_port() {
        let c = classify(
            vec![
                usb("a", 0x10c4, 0xea70, Some(0)),
                usb("b", 0x10c4, 0xea70, Some(1)),
                usb("c", 0x1234, 0x5678, Some(0)),
                other("d", "pci"),
            ],
            &links(),
        );
        assert_eq!(
            c[0].role_text().as_deref(),
            Some("FTX-1 CAT-1 Enhanced, programming port")
        );
        assert!(c[0].reason.contains("candidate, not proof"));
        assert_eq!(
            c[1].role_text().as_deref(),
            Some("FTX-1 CAT-2 Standard, not a programming port")
        );
        assert!(c[1].reason.contains("not a programming port"));
        assert_eq!(c[2].role_text(), None);
        assert!(c[2].reason.contains("1234:5678"));
        assert!(c[3].reason.contains("not a USB serial port"));
        assert_eq!(
            [
                PortClass::Candidate,
                PortClass::InterfaceUnknown,
                PortClass::NotProgramming,
                PortClass::Other
            ]
            .map(PortClass::key),
            ["candidate", "interface_unknown", "not_programming", "other"]
        );
        assert!(!PortClass::NotProgramming.is_offered() && !PortClass::Other.is_offered());
    }

    #[test]
    fn a_usb_port_without_ids_cannot_match() {
        let mut p = usb("x", 1, 2, None);
        p.vid = None;
        let c = classify(vec![p], &links());
        assert_eq!(c[0].class, PortClass::Other);
    }
}
