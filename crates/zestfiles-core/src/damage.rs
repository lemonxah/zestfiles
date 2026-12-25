const TOKENS: &[&[u8]] = &[
    b"\0",
    b"\n",
    b"\r\n",
    b"%",
    b"%f",
    b"%zz",
    b"=",
    b";",
    b":",
    b"/",
    b"//",
    b"\\",
    b"\"",
    b"'",
    b"[",
    b"]",
    b"{",
    b"}",
    b"*",
    b"..",
    b"-",
    b"\xff",
    b"\xff\xff\xff\xff",
    b"\0\0\0\0",
    b"\x7f\xff\xff\xff",
    b"\x80\0\0\0",
    b"\xc3",
    b"\xe2\x82",
    b"\xf0\x9f\x8e",
    "é".as_bytes(),
    "\u{202e}".as_bytes(),
    "\u{fffd}".as_bytes(),
    b"99999999999999999999999",
    b"-1",
    b"NaN",
    b"1e999",
    b"<",
    b">",
    b"&#x0;",
    b"<!--",
];

struct Random(u64);

impl Random {
    fn below(&mut self, count: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % count.max(1) as u64) as usize
    }
}

pub(crate) fn damaged(samples: &[&[u8]], count: usize, check: impl Fn(&[u8])) {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    for sample in samples {
        check(sample);
        for end in 0..sample.len().min(300) {
            check(&sample[..end]);
        }
    }
    for _ in 0..count {
        let mut bytes = samples[random.below(samples.len())].to_vec();
        for _ in 0..=random.below(4) {
            let at = random.below(bytes.len() + 1);
            match random.below(6) {
                0 if at < bytes.len() => bytes[at] ^= 1 << random.below(8),
                1 if at < bytes.len() => bytes[at] = random.below(256) as u8,
                2 => {
                    let end = (at + 1 + random.below(24)).min(bytes.len());
                    bytes.drain(at..end);
                }
                3 => {
                    let end = (at + 1 + random.below(64)).min(bytes.len());
                    let again = bytes[at..end].to_vec();
                    bytes.splice(at..at, again);
                }
                4 => {
                    let other = samples[random.below(samples.len())];
                    let from = random.below(other.len() + 1);
                    bytes.truncate(at);
                    bytes.extend(&other[from..]);
                }
                _ => {
                    let token = TOKENS[random.below(TOKENS.len())];
                    bytes.splice(at..at, token.iter().copied());
                }
            }
        }
        check(&bytes);
    }
}

pub(crate) fn damaged_text(samples: &[&str], count: usize, check: impl Fn(&str)) {
    let samples: Vec<&[u8]> = samples.iter().map(|text| text.as_bytes()).collect();
    damaged(&samples, count, |bytes| {
        check(&String::from_utf8_lossy(bytes));
    });
}
