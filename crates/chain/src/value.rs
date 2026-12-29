//! Addresses and amounts, as the chain writes them.

use anyhow::{Context, Result, ensure};
use sha3::{Digest, Keccak256};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The number of an event, from its description
pub fn topic(event: &str) -> String {
    format!("0x{}", hex(&Keccak256::digest(event)))
}

fn is_hex(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// An address in small letters. Refuses anything that could be a secret,
/// without repeating it, and an address with a typing mistake.
pub fn address(text: &str) -> Result<String> {
    let text = text.trim();
    let digits = text.strip_prefix("0x").unwrap_or(text);
    ensure!(
        !(digits.len() == 64 && is_hex(digits)) && text.split_whitespace().count() < 12,
        "this looks like a private key or a recovery phrase. Langrad never needs it. Never give it to anyone"
    );
    ensure!(
        text.starts_with("0x") && digits.len() == 40 && is_hex(digits),
        "this is not an address. An address is 0x and 40 letters or digits"
    );
    let small = format!("0x{}", digits.to_lowercase());
    let one_case = digits == digits.to_lowercase() || digits == digits.to_uppercase();
    ensure!(
        one_case || pretty(&small) == text,
        "this address has a typing mistake: its capital letters do not fit"
    );
    Ok(small)
}

/// An address with the capital letters that reveal typing mistakes (EIP-55)
pub fn pretty(small: &str) -> String {
    let digits = small.trim_start_matches("0x");
    let check = hex(&Keccak256::digest(digits));
    let letters = digits
        .chars()
        .zip(check.chars())
        .map(|(c, k)| if k >= '8' { c.to_ascii_uppercase() } else { c });
    format!("0x{}", letters.collect::<String>())
}

/// How an address is written in a search for events
pub fn padded(address: &str) -> String {
    format!("0x{:0>64}", address.trim_start_matches("0x"))
}

/// The address inside a 32-byte word
pub fn unpadded(word: &str) -> Result<String> {
    let digits = word.trim_start_matches("0x");
    ensure!(digits.len() == 64 && is_hex(digits), "not an address word");
    Ok(format!("0x{}", digits[24..].to_lowercase()))
}

/// A hexadecimal number as decimal digits, however long it is
pub fn decimal(hex: &str) -> Result<String> {
    let digits = hex.trim_start_matches("0x");
    ensure!(digits.len() <= 64 && is_hex(digits), "not a number");
    let mut out: Vec<u8> = vec![0]; // lowest digit first
    for d in digits.chars().filter_map(|c| c.to_digit(16)) {
        let mut carry = d;
        for x in &mut out {
            carry += u32::from(*x) * 16;
            *x = (carry % 10) as u8;
            carry /= 10;
        }
        while carry > 0 {
            out.push((carry % 10) as u8);
            carry /= 10;
        }
    }
    while out.len() > 1 && out.last() == Some(&0) {
        out.pop();
    }
    Ok(out.iter().rev().map(|d| (b'0' + d) as char).collect())
}

/// Compare two whole numbers written without leading zeros
pub fn at_least(a: &str, b: &str) -> bool {
    (a.len(), a) >= (b.len(), b)
}

/// `1500000`, with 6 places after the point, is `1.5`
pub fn shown(whole: &str, places: usize) -> String {
    let all = format!("{whole:0>width$}", width = places + 1);
    let (a, b) = all.split_at(all.len() - places);
    let b = b.trim_end_matches('0');
    if b.is_empty() {
        a.to_string()
    } else {
        format!("{a}.{b}")
    }
}

/// `1.5`, with 6 places after the point, is `1500000`
pub fn smallest(amount: &str, places: usize) -> Result<String> {
    let (a, b) = amount.trim().split_once('.').unwrap_or((amount.trim(), ""));
    let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
    ensure!(
        !a.is_empty() && digits(a) && digits(b),
        "give an amount such as 1000 or 0.5"
    );
    ensure!(
        b.len() <= places && a.len() <= 60,
        "this amount has more than {places} places after the point"
    );
    let all = format!("{a}{b:0<places$}");
    let all = all.trim_start_matches('0');
    Ok(if all.is_empty() { "0" } else { all }.to_string())
}

pub fn number(hex: &str) -> Result<u128> {
    u128::from_str_radix(hex.trim_start_matches("0x"), 16).context("not a number")
}

/// The name a token gives itself. Anyone can choose any name, so only plain
/// letters and digits are kept, and never many.
pub fn symbol(answer: &str) -> Option<String> {
    let digits = answer.trim_start_matches("0x");
    if !is_hex(digits) || digits.len() < 64 {
        return None;
    }
    let bytes: Vec<u8> = (0..digits.len() / 2)
        .filter_map(|i| u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).ok())
        .collect();
    // Either a text with its length in front, or 32 bytes filled with zeros.
    let raw = if bytes.len() >= 96 {
        let length = usize::from(bytes[63]);
        bytes.get(64..64 + length)?
    } else {
        &bytes[..32]
    };
    let name: String = raw
        .iter()
        .map(|b| *b as char)
        .filter(|c| c.is_ascii_alphanumeric() || ".-$".contains(*c))
        .take(12)
        .collect();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        // From the text of EIP-55
        let good = "0x5aAeb6053F3E94C9b9A09f33669435E7Ef1BeAed";
        assert_eq!(address(good).unwrap(), good.to_lowercase());
        assert_eq!(pretty(&good.to_lowercase()), good);
        assert!(address(&good.replace("5aA", "5AA")).is_err());
        assert!(address("0x12").is_err());
        assert_eq!(
            unpadded(&padded(&good.to_lowercase())).unwrap(),
            good.to_lowercase()
        );
    }

    #[test]
    fn secrets_are_refused_and_not_repeated() {
        let key = "ab".repeat(32);
        let phrase = "legal winner thank year wave sausage worth useful legal winner thank yellow";
        for secret in [key.clone(), format!("0x{key}"), phrase.to_string()] {
            let e = address(&secret).unwrap_err().to_string();
            assert!(e.contains("private key") && !e.contains(&secret));
        }
    }

    #[test]
    fn events_have_the_known_numbers() {
        assert_eq!(
            topic("Transfer(address,address,uint256)"),
            "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef"
        );
    }

    #[test]
    fn amounts() {
        assert_eq!(decimal("0x0").unwrap(), "0");
        assert_eq!(decimal("0x00ff").unwrap(), "255");
        let most = "115792089237316195423570985008687907853269984665640564039457584007913129639935";
        assert_eq!(decimal(&"f".repeat(64)).unwrap(), most);
        assert_eq!(shown("1500000", 6), "1.5");
        assert_eq!(shown("5", 6), "0.000005");
        assert_eq!(shown("7", 0), "7");
        assert_eq!(smallest("1.5", 6).unwrap(), "1500000");
        assert_eq!(smallest("0.0", 6).unwrap(), "0");
        assert!(smallest("0.0000001", 6).is_err());
        assert!(smallest("-1", 6).is_err());
        assert!(smallest("", 6).is_err());
        assert!(at_least("100", "99") && at_least("5", "5") && !at_least("99", "100"));
    }

    #[test]
    fn token_names_are_cleaned() {
        let word = |s: &str| format!("{:0<64}", hex(s.as_bytes()));
        let text = |s: &str| format!("0x{:064x}{:064x}{}", 32, s.len(), word(s));
        assert_eq!(symbol(&text("WETH")).unwrap(), "WETH");
        assert_eq!(symbol(&format!("0x{}", word("MKR"))).unwrap(), "MKR");
        assert_eq!(symbol(&text("<b>US DC\u{202e}")).unwrap(), "bUSDC");
        assert_eq!(symbol("0x"), None);
    }
}
