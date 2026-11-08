//! Hex text and digests, as the transcript format writes them.

use sha2::{Digest, Sha256};

/// `41 30 52` (lower case, one space between bytes).
pub fn encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 3);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// Bytes of a hex text; white space between digits is ignored.
pub fn decode(text: &str) -> Result<Vec<u8>, String> {
    let digits: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    if !digits.len().is_multiple_of(2) {
        return Err(format!("odd number of hex digits in {text:?}"));
    }
    digits
        .chunks(2)
        .map(|p| {
            let pair: String = p.iter().collect();
            u8::from_str_radix(&pair, 16).map_err(|_| format!("{pair:?} is not hex"))
        })
        .collect()
}

pub fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_errors() {
        assert_eq!(encode(&[]), "");
        assert_eq!(encode(&[0x41, 0x0a, 0xff]), "41 0a ff");
        assert_eq!(decode("41 0a ff").unwrap(), vec![0x41, 0x0a, 0xff]);
        assert_eq!(decode("410aFF").unwrap(), vec![0x41, 0x0a, 0xff]);
        assert!(decode("4").is_err());
        assert!(decode("zz").is_err());
        assert_eq!(
            sha256(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
