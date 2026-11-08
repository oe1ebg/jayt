//! The port settings of a radio, read from the `link` section of `spec/dictionary/protocol_<radio>.json` (R5: no
//! second copy of a number the spec has).

use serde_json::Value;

/// The two radios. The key is the one the protocol dictionaries and the gate use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Radio {
    Ftx1,
    Ft3185,
}

impl Radio {
    pub const ALL: [Radio; 2] = [Radio::Ftx1, Radio::Ft3185];

    pub fn key(self) -> &'static str {
        match self {
            Radio::Ftx1 => "ftx1",
            Radio::Ft3185 => "ft3185",
        }
    }

    pub fn parse(text: &str) -> Option<Radio> {
        Radio::ALL.into_iter().find(|r| r.key() == text)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parity {
    None,
    Even,
    Odd,
}

impl Parity {
    /// The word the dictionary uses.
    pub fn key(self) -> &'static str {
        match self {
            Parity::None => "none",
            Parity::Even => "even",
            Parity::Odd => "odd",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowControl {
    None,
    Software,
    Hardware,
}

impl FlowControl {
    /// The word the dictionary uses.
    pub fn key(self) -> &'static str {
        match self {
            FlowControl::None => "none",
            FlowControl::Software => "software",
            FlowControl::Hardware => "hardware",
        }
    }
}

/// The link description could not be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LinkError {
    #[error("link description: {0}")]
    Spec(String),
    #[error("baud rate {0} is not one the radio offers ({1:?})")]
    Baud(u32, Vec<u32>),
}

/// Serial settings and USB identity of one radio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub radio: Radio,
    pub default_baud: u32,
    /// The rates the radio offers; a fixed rate must be one of them.
    pub allowed_bauds: Vec<u32>,
    pub data_bits: u8,
    pub parity: Parity,
    pub stop_bits: u8,
    pub flow_control: FlowControl,
    /// The spec says DTR and RTS are set high after open (FT-3185). `false`: leave them as the OS has them.
    pub assert_dtr_rts: bool,
    /// USB identity of the radio's bridge (`link.transport.vid` / `pid`).
    pub vid: u16,
    pub pid: u16,
    /// The radio's name in the dictionary (`radio`), e.g. for messages.
    pub radio_name: String,
    /// The ports of the USB bridge (`link.transport.ports`).
    pub ports: Vec<LinkPort>,
}

/// One port of a radio's USB bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkPort {
    pub key: String,
    pub name: String,
    /// The USB interface number the OS reports for this port, where the spec knows it.
    pub usb_interface: Option<u8>,
    /// A vendor-program/jayt programming port.
    pub programming: bool,
}

fn bad(what: impl Into<String>) -> LinkError {
    LinkError::Spec(what.into())
}

fn hex16(doc: &Value, pointer: &str) -> Result<u16, LinkError> {
    let text = doc
        .pointer(pointer)
        .and_then(Value::as_str)
        .ok_or_else(|| bad(format!("no {pointer}")))?;
    u16::from_str_radix(text, 16).map_err(|_| bad(format!("{pointer}: {text:?} is not hex")))
}

fn small(doc: &Value, pointer: &str) -> Result<u8, LinkError> {
    doc.pointer(pointer)
        .and_then(Value::as_u64)
        .and_then(|n| u8::try_from(n).ok())
        .ok_or_else(|| bad(format!("no number at {pointer}")))
}

impl Link {
    /// The link of `radio` from the embedded dictionary.
    pub fn for_radio(radio: Radio) -> Result<Link, LinkError> {
        let spec = crate::spec::spec().map_err(|e| bad(e.to_string()))?;
        let doc = match radio {
            Radio::Ftx1 => &spec.protocol_ftx1,
            Radio::Ft3185 => &spec.protocol_ft3185,
        };
        Link::from_document(radio, doc)
    }

    /// The link of a protocol document.
    pub fn from_document(radio: Radio, doc: &Value) -> Result<Link, LinkError> {
        let baud = |p: &str| {
            doc.pointer(p)
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok())
        };
        let default_baud = baud("/link/serial/baud/default").ok_or_else(|| bad("baud.default"))?;
        let allowed_bauds: Vec<u32> = doc
            .pointer("/link/serial/baud/allowed")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("baud.allowed"))?
            .iter()
            .map(|v| {
                v.as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or_else(|| bad("baud.allowed holds a non-number"))
            })
            .collect::<Result<_, _>>()?;
        if !allowed_bauds.contains(&default_baud) {
            return Err(bad("the default rate is not among the allowed rates"));
        }
        let parity = match doc.pointer("/link/serial/parity").and_then(Value::as_str) {
            Some("none") => Parity::None,
            Some("even") => Parity::Even,
            Some("odd") => Parity::Odd,
            other => return Err(bad(format!("parity {other:?}"))),
        };
        let flow_control = match doc
            .pointer("/link/serial/flow_control")
            .and_then(Value::as_str)
        {
            Some("none") => FlowControl::None,
            Some("software") => FlowControl::Software,
            Some("hardware") => FlowControl::Hardware,
            other => return Err(bad(format!("flow_control {other:?}"))),
        };
        let data_bits = small(doc, "/link/serial/data_bits")?;
        if !(5..=8).contains(&data_bits) {
            return Err(bad(format!("data_bits {data_bits}")));
        }
        let stop_bits = small(doc, "/link/serial/stop_bits/default")?;
        if !(1..=2).contains(&stop_bits) {
            return Err(bad(format!("stop_bits {stop_bits}")));
        }
        let assert_dtr_rts = doc
            .pointer("/link/serial/rts_dtr")
            .and_then(Value::as_str)
            .is_some_and(|t| t.contains("set high"));
        let radio_name = doc
            .pointer("/radio")
            .and_then(Value::as_str)
            .ok_or_else(|| bad("no radio name"))?
            .to_owned();
        let ports = doc
            .pointer("/link/transport/ports")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("no link.transport.ports"))?
            .iter()
            .map(|p| {
                let text = |k: &str| {
                    p.get(k)
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .ok_or_else(|| bad(format!("a transport port has no {k}")))
                };
                let usb_interface = match p.get("usb_interface") {
                    None | Some(Value::Null) => None,
                    Some(v) => Some(
                        v.as_u64()
                            .and_then(|n| u8::try_from(n).ok())
                            .ok_or_else(|| bad("usb_interface is not a small number"))?,
                    ),
                };
                Ok(LinkPort {
                    key: text("key")?,
                    name: text("name")?,
                    usb_interface,
                    programming: p
                        .get("programming")
                        .and_then(Value::as_bool)
                        .ok_or_else(|| bad("a transport port has no programming flag"))?,
                })
            })
            .collect::<Result<Vec<_>, LinkError>>()?;
        Ok(Link {
            radio,
            default_baud,
            allowed_bauds,
            data_bits,
            parity,
            stop_bits,
            flow_control,
            assert_dtr_rts,
            vid: hex16(doc, "/link/transport/vid")?,
            pid: hex16(doc, "/link/transport/pid")?,
            radio_name,
            ports,
        })
    }

    /// `rate` if the radio offers it.
    pub fn check_baud(&self, rate: u32) -> Result<u32, LinkError> {
        if self.allowed_bauds.contains(&rate) {
            Ok(rate)
        } else {
            Err(LinkError::Baud(rate, self.allowed_bauds.clone()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc() -> Value {
        json!({"radio": "FTX-1", "link": {
        "transport": {"vid": "10c4", "pid": "ea70", "ports": [
            {"key": "cat1", "name": "CAT-1", "usb_interface": 0, "programming": true},
            {"key": "cat3", "name": "CAT-3", "usb_interface": null, "programming": false}]},
        "serial": {
            "data_bits": 8, "parity": "none", "flow_control": "none",
            "stop_bits": {"default": 1},
            "baud": {"default": 38400, "allowed": [4800, 38400]},
            "rts_dtr": "DTR and RTS set high after open"
        }}})
    }

    #[test]
    fn embedded_dictionaries_load() {
        let a = Link::for_radio(Radio::Ftx1).unwrap();
        assert_eq!((a.vid, a.pid), (0x10c4, 0xea70));
        assert_eq!((a.default_baud, a.stop_bits, a.data_bits), (38400, 1, 8));
        assert!(!a.assert_dtr_rts);
        assert_eq!(a.radio_name, "FTX-1");
        let keys: Vec<_> = a
            .ports
            .iter()
            .map(|p| (p.key.as_str(), p.usb_interface, p.programming))
            .collect();
        assert_eq!(
            keys,
            [
                ("cat1", Some(0), true),
                ("cat2", Some(1), false),
                ("cat3", None, false)
            ]
        );
        assert_eq!(a.parity, Parity::None);
        assert_eq!(a.flow_control, FlowControl::None);
        let b = Link::for_radio(Radio::Ft3185).unwrap();
        assert_eq!((b.default_baud, b.stop_bits), (115200, 2));
        assert!(b.assert_dtr_rts);
    }

    #[test]
    fn parity_and_flow_control_have_the_dictionary_words() {
        let words: Vec<_> = [Parity::None, Parity::Even, Parity::Odd]
            .into_iter()
            .map(Parity::key)
            .collect();
        assert_eq!(words, ["none", "even", "odd"]);
        let words: Vec<_> = [
            FlowControl::None,
            FlowControl::Software,
            FlowControl::Hardware,
        ]
        .into_iter()
        .map(FlowControl::key)
        .collect();
        assert_eq!(words, ["none", "software", "hardware"]);
    }

    #[test]
    fn radio_keys() {
        for r in Radio::ALL {
            assert_eq!(Radio::parse(r.key()), Some(r));
        }
        assert_eq!(Radio::parse("ft991"), None);
    }

    #[test]
    fn document_variants() {
        let l = Link::from_document(Radio::Ftx1, &doc()).unwrap();
        assert!(l.assert_dtr_rts);
        assert_eq!(l.check_baud(4800), Ok(4800));
        assert_eq!(
            l.check_baud(9600),
            Err(LinkError::Baud(9600, vec![4800, 38400]))
        );
        let mut d = doc();
        d["link"]["serial"]["parity"] = json!("even");
        d["link"]["serial"]["flow_control"] = json!("hardware");
        let l = Link::from_document(Radio::Ftx1, &d).unwrap();
        assert_eq!(
            (l.parity, l.flow_control),
            (Parity::Even, FlowControl::Hardware)
        );
        d["link"]["serial"]["parity"] = json!("odd");
        d["link"]["serial"]["flow_control"] = json!("software");
        let l = Link::from_document(Radio::Ftx1, &d).unwrap();
        assert_eq!(
            (l.parity, l.flow_control),
            (Parity::Odd, FlowControl::Software)
        );
        d["link"]["serial"]["rts_dtr"] = json!("as the OS has it");
        assert!(!Link::from_document(Radio::Ftx1, &d).unwrap().assert_dtr_rts);
    }

    #[test]
    fn broken_documents_are_refused() {
        let cases: Vec<(&str, Value)> = vec![
            ("/link/serial/baud/default", json!("fast")),
            ("/link/serial/baud/default", json!(1200)),
            ("/link/serial/baud/allowed", json!(5)),
            ("/link/serial/baud/allowed", json!(["x"])),
            ("/link/serial/parity", json!("mark")),
            ("/link/serial/flow_control", json!("dtr")),
            ("/link/serial/data_bits", json!(9)),
            ("/link/serial/data_bits", json!("8")),
            ("/link/serial/stop_bits/default", json!(3)),
            ("/link/transport/vid", json!("xyz")),
            ("/link/transport/pid", json!(1)),
            ("/radio", json!(1)),
            ("/link/transport/ports", json!(1)),
            ("/link/transport/ports/0/key", json!(1)),
            ("/link/transport/ports/0/usb_interface", json!("0")),
            ("/link/transport/ports/0/programming", json!("yes")),
        ];
        for (pointer, value) in cases {
            let mut d = doc();
            *d.pointer_mut(pointer).unwrap() = value.clone();
            assert!(
                Link::from_document(Radio::Ftx1, &d).is_err(),
                "{pointer} = {value}"
            );
        }
        assert!(Link::from_document(Radio::Ftx1, &json!({})).is_err());
    }
}
