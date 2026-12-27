use std::collections::HashMap;
use std::io::{Read, Write};

use structopt::StructOpt;

#[derive(StructOpt)]
enum Command {
    Encode,
    Decode,
}

/// Represents a string of 4, 8 or 12 bits
#[derive(Clone, Copy)]
enum BitstringLen {
    Bits4(u16),
    Bits8(u16),
    Bits12(u16),
}

pub struct Dict<'a> {
    bits12: [&'a str; 4096],
    bits8: [&'a str; 256],
    bits4: [&'a str; 16],
    reverse: HashMap<&'a str, BitstringLen>,
}
impl<'a> Dict<'a> {
    pub fn new() -> Self {
        let bits12: [&str; 4096] = include_str!("12bit.txt")
            .split_whitespace()
            .collect::<Vec<&str>>()
            .try_into()
            .expect("Error parsing 12bit.txt");
        let bits8: [&str; 256] = include_str!("8bit.txt")
            .split_whitespace()
            .collect::<Vec<&str>>()
            .try_into()
            .expect("Error parsing 4bit.txt");
        let bits4: [&str; 16] = include_str!("4bit.txt")
            .split_whitespace()
            .collect::<Vec<&str>>()
            .try_into()
            .expect("Error parsing 4bit.txt");

        let mut reverse = HashMap::new();

        for (i, s) in bits12.iter().enumerate() {
            let bitstring = BitstringLen::Bits12(i.try_into().unwrap());
            let e = reverse.insert(*s, bitstring);

            if e.is_some() {
                panic!("duplicate string {}", s);
            }
        }

        for (i, s) in bits8.iter().enumerate() {
            let bitstring = BitstringLen::Bits8(i.try_into().unwrap());
            let e = reverse.insert(*s, bitstring);

            if e.is_some() {
                panic!("duplicate string {}", s);
            }
        }

        for (i, s) in bits4.iter().enumerate() {
            let bitstring = BitstringLen::Bits4(i.try_into().unwrap());
            let e = reverse.insert(*s, bitstring);

            if e.is_some() {
                panic!("duplicate string {}", s);
            }
        }

        Dict {
            bits12,
            bits8,
            bits4,
            reverse,
        }
    }

    fn encode_trailer(&self, trailer: &Trailer, ret: &mut String) {
        match trailer {
            Trailer::Bits0 => (),
            Trailer::Bits4(x) => {
                if !ret.is_empty() {
                    ret.push(' ');
                }
                ret.push_str(self.bits4[*x as usize]);
            }
            Trailer::Bits8(x) => {
                if !ret.is_empty() {
                    ret.push(' ');
                }
                ret.push_str(self.bits8[*x as usize]);
            }
        }
    }

    fn encode_bits12(&self, x: u16, ret: &mut String) {
        if !ret.is_empty() {
            ret.push(' ');
        }
        ret.push_str(self.bits12[x as usize]);
    }

    pub fn encode(&self, data: &[u8]) -> String {
        let (seq, trailer) = convert_to_12bit(data);

        let mut ret = String::new();

        for x in &seq {
            self.encode_bits12(*x, &mut ret);
        }

        self.encode_trailer(&trailer, &mut ret);

        ret
    }

    fn decode_word(&self, w: &str) -> Result<BitstringLen, anyhow::Error> {
        self.reverse
            .get(w)
            .copied()
            .ok_or(anyhow::anyhow!("Unknown word {}", w))
    }

    pub fn decode(&self, data: &str) -> Result<Vec<u8>, anyhow::Error> {
        let bitstrings = data
            .split_whitespace()
            .map(|x| self.decode_word(x))
            .collect::<Result<Vec<BitstringLen>, anyhow::Error>>()?;

        bitstrings_to_bytes(&bitstrings)
    }
}

enum Trailer {
    Bits0,
    Bits4(u16),
    Bits8(u16),
}
impl Trailer {
    fn new(len: usize, x: u16) -> Self {
        match len % 3 {
            0 => Trailer::Bits0,
            1 => {
                assert!(x < 256);
                Trailer::Bits8(x)
            }
            2 => {
                assert!(x < 16);
                Trailer::Bits4(x)
            }
            _ => unreachable!(),
        }
    }
}

/// Convert the sequence of data into a sequence of 12-bit values, and optionally a trailing 8-bit
/// value or 4-bit value
fn convert_to_12bit(data: &[u8]) -> (Vec<u16>, Trailer) {
    let mut ret = Vec::new();
    let mut x = 0;

    // Add a single byte to the output when x has 0 bits in it already
    fn add_offset_0(byte: u8, _ret: &mut Vec<u16>, x: &mut u16) {
        assert_eq!(*x, 0);
        *x = byte as u16;
    }

    // Add a single byte to the output when x has 4 bits in it already
    // The full byte
    fn add_offset_4(byte: u8, ret: &mut Vec<u16>, x: &mut u16) {
        let b = (byte as u16) << 4;
        ret.push(*x | b);
        *x = 0;
    }

    // Add a single byte to the output when x has 8 bits in it already
    // The lower 4 bits of the byte go into x which then gets added to the output, and the higher 4
    // bits go into x
    fn add_offset_8(byte: u8, ret: &mut Vec<u16>, x: &mut u16) {
        let lower = (0b00001111 & byte) as u16;
        let upper = (0b11110000 & byte) as u16;
        *x |= lower << 8;
        ret.push(*x);
        *x = upper >> 4;
    }

    let fns = [add_offset_0, add_offset_8, add_offset_4]
        .into_iter()
        .cycle();

    for (b, f) in data.iter().zip(fns) {
        f(*b, &mut ret, &mut x);
    }
    let trailer = Trailer::new(data.len(), x);

    for b in &ret {
        assert!(*b < 4096);
    }

    (ret, trailer)
}

#[derive(Clone, Copy)]
enum DecodeTrailer {
    Bits0,
    Bits4(u8),
}
impl DecodeTrailer {
    fn from_u4(b: u16) -> Self {
        assert!(b < 16);
        DecodeTrailer::Bits4(b.try_into().unwrap())
    }
}

fn bitstrings_to_bytes(bitstrings: &[BitstringLen]) -> Result<Vec<u8>, anyhow::Error> {
    // Decode a single bitstringlen onto ret, assuming there's no current decode trailer
    fn decode_offset_0(b: BitstringLen, ret: &mut Vec<u8>) -> DecodeTrailer {
        match b {
            BitstringLen::Bits4(y) => DecodeTrailer::from_u4(y),
            BitstringLen::Bits8(y) => {
                ret.push(y.try_into().unwrap());
                DecodeTrailer::Bits0
            }
            BitstringLen::Bits12(y) => {
                let lower: u8 = (y & 0x00ff).try_into().unwrap();
                let upper: u16 = (y & 0xff00) >> 8;
                assert!(upper < 16);
                ret.push(lower);
                DecodeTrailer::from_u4(upper)
            }
        }
    }

    // Decode a single bitstringlen onto ret, assuming there's a 4 bit decode trailer passed as the
    // t variable
    fn decode_offset_4(b: BitstringLen, ret: &mut Vec<u8>, t: u8) -> DecodeTrailer {
        match b {
            BitstringLen::Bits4(y) => {
                let y: u8 = y.try_into().unwrap();
                let byte = t | (y << 4);
                ret.push(byte);
                DecodeTrailer::Bits0
            }
            BitstringLen::Bits8(y) => {
                let lower: u8 = (y & 0x000f).try_into().unwrap();
                let upper: u8 = ((y & 0x00f0) >> 4).try_into().unwrap();
                let byte = t | (lower << 4);
                ret.push(byte);
                DecodeTrailer::Bits4(upper)
            }
            BitstringLen::Bits12(y) => {
                // Lower 4 bits
                let lower: u8 = (y & 0x000f).try_into().unwrap();
                // Upper 8 bits
                let upper: u8 = ((y & 0x0ff0) >> 4).try_into().unwrap();

                let byte = (lower << 4) | t;
                ret.push(byte);
                ret.push(upper);

                DecodeTrailer::Bits0
            }
        }
    }

    let mut ret = Vec::new();
    let mut trailer = DecodeTrailer::Bits0;

    for bitstring in bitstrings {
        trailer = match trailer {
            DecodeTrailer::Bits0 => decode_offset_0(*bitstring, &mut ret),
            DecodeTrailer::Bits4(t) => decode_offset_4(*bitstring, &mut ret, t),
        };
    }

    if let DecodeTrailer::Bits4(_) = trailer {
        anyhow::bail!("Decoded string is not a multiple of 8 bits");
    }

    Ok(ret)
}

fn main() -> Result<(), anyhow::Error> {
    let opt = Command::from_args();

    let dict = Dict::new();

    let mut stdin = Vec::new();
    std::io::stdin().lock().read_to_end(&mut stdin)?;

    match opt {
        Command::Encode => {
            println!("{}", dict.encode(&stdin));
        }
        Command::Decode => {
            let stdin = String::from_utf8(stdin)?;
            let data = dict.decode(&stdin)?;
            let mut stdout = std::io::stdout().lock();
            stdout.write_all(&data)?;
            stdout.flush()?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod test {
    use super::Dict;

    #[test]
    fn test_ok_loop() {
        let testdata: [(&[u8], &str); 16] = [
            (b"", ""),
            (b"a", "gumball"),
            (b"aa", "bring jellied"),
            (b"aaa", "bring grader"),
            (b"aaaa", "bring grader gumball"),
            (b"aaaaa", "bring grader bring jellied"),
            (b"aaaaaa", "bring grader bring grader"),
            (b"aaaaaaa", "bring grader bring grader gumball"),
            (b"aaaaaaaa", "bring grader bring grader bring jellied"),
            (b"aaaaaaaaa", "bring grader bring grader bring grader"),
            (
                b"aaaaaaaaaa",
                "bring grader bring grader bring grader gumball",
            ),
            (
                b"aaaaaaaaaaa",
                "bring grader bring grader bring grader bring jellied",
            ),
            (
                b"aaaaaaaaaaaa",
                "bring grader bring grader bring grader bring grader",
            ),
            (
                b"aaaaaaaaaaaaa",
                "bring grader bring grader bring grader bring grader gumball",
            ),
            (
                b"aaaaaaaaaaaaaa",
                "bring grader bring grader bring grader bring grader bring jellied",
            ),
            (
                b"aaaaaaaaaaaaaaa",
                "bring grader bring grader bring grader bring grader bring grader",
            ),
        ];
        let dict = Dict::new();

        for (bytes, string) in testdata {
            assert_eq!(dict.encode(bytes), string);
            assert_eq!(bytes, dict.decode(string).unwrap());
        }
    }
}
