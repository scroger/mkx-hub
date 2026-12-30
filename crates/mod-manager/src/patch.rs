//! Bounded VCDIFF reader for the catalogued MKX patches. Uses the RFC 3284
//! default code table and xdelta's checksummed windows and XZ sections.
//! Source/target paths embedded in the application header are never used.
use std::{
    borrow::Cow,
    io::{self, ErrorKind, Result},
};
use xz2::stream::{Action, Stream};

const MAX_WINDOW: usize = 8 << 20;
const MAX_TARGET: usize = 256 << 20;
const MAX_PATCH: usize = 32 << 20;
const MAX_XZ: u64 = 64 << 20;
fn invalid() -> io::Error {
    ErrorKind::InvalidData.into()
}

#[derive(Clone, Copy)]
struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        self.0.split_off(..n).ok_or_else(invalid)
    }
    fn byte(&mut self) -> Result<usize> {
        Ok(self.take(1)?[0] as usize)
    }
    fn size(&mut self) -> Result<usize> {
        let mut n = 0usize;
        for _ in 0..5 {
            let b = self.byte()?;
            n = n
                .checked_mul(128)
                .and_then(|v| v.checked_add(b & 127))
                .ok_or_else(invalid)?;
            if b < 128 {
                return Ok(n);
            }
        }
        Err(invalid())
    }
    fn done(self) -> Result<()> {
        self.0.is_empty().then_some(()).ok_or_else(invalid)
    }
}

// One persistent stream per section kind. xdelta flushes between windows
// without writing an XZ footer. Both compressed and decoded lengths must match.
fn section<'a>(
    input: &'a [u8],
    compressed: bool,
    stream: &mut Option<Stream>,
) -> Result<Cow<'a, [u8]>> {
    if !compressed {
        return Ok(Cow::Borrowed(input));
    }
    let mut data = Input(input);
    let len = data.size()?;
    if len == 0 || len > MAX_WINDOW * 2 {
        return Err(invalid());
    }
    if stream.is_none() {
        *stream = Some(Stream::new_stream_decoder(MAX_XZ, 0).map_err(|_| invalid())?);
    }
    let decoder = stream.as_mut().ok_or_else(invalid)?;
    let mut out = vec![0; len + 1];
    let (a, b) = (decoder.total_in(), decoder.total_out());
    decoder
        .process(data.0, &mut out, Action::Run)
        .map_err(|_| invalid())?;
    if decoder.total_in() - a != data.0.len() as u64 || decoder.total_out() - b != len as u64 {
        return Err(invalid());
    }
    out.truncate(len);
    Ok(Cow::Owned(out))
}

struct Window<'a> {
    source: &'a [u8],
    target: &'a mut Vec<u8>,
    start: usize,
    end: usize,
    literals: Input<'a>,
    instructions: Input<'a>,
    addresses: Input<'a>,
    near: [usize; 4],
    next: usize,
    same: [usize; 768],
}

impl Window<'_> {
    fn count(&mut self, size: usize) -> Result<usize> {
        let n = if size == 0 {
            self.instructions.size()?
        } else {
            size
        };
        if n == 0 || n > self.end - self.target.len() {
            return Err(invalid());
        }
        Ok(n)
    }

    fn add(&mut self, size: usize) -> Result<()> {
        let n = self.count(size)?;
        self.target.extend_from_slice(self.literals.take(n)?);
        Ok(())
    }

    fn copy(&mut self, size: usize, mode: usize) -> Result<()> {
        let n = self.count(size)?;
        let here = self.source.len() + (self.target.len() - self.start);
        let addr = match mode {
            0 => self.addresses.size()?,
            1 => here
                .checked_sub(self.addresses.size()?)
                .ok_or_else(invalid)?,
            2..=5 => self.near[mode - 2]
                .checked_add(self.addresses.size()?)
                .ok_or_else(invalid)?,
            6..=8 => self.same[(mode - 6) * 256 + self.addresses.byte()?],
            _ => return Err(invalid()),
        };
        if addr >= here {
            return Err(invalid());
        }
        self.near[self.next] = addr;
        self.next = (self.next + 1) % 4;
        self.same[addr % 768] = addr;
        if addr < self.source.len() {
            self.target
                .extend_from_slice(self.source.get(addr..addr + n).ok_or_else(invalid)?);
        } else {
            // VCDIFF permits overlapping target copies (including runs).
            let begin = self.start + (addr - self.source.len());
            let mut left = n;
            while left > 0 {
                let part = left.min(self.target.len() - begin);
                self.target.extend_from_within(begin..begin + part);
                left -= part;
            }
        }
        Ok(())
    }

    fn decode(mut self) -> Result<()> {
        while self.target.len() < self.end {
            let code = self.instructions.byte()?;
            match code {
                0 => {
                    let n = self.count(0)?;
                    self.target
                        .resize(self.target.len() + n, self.literals.byte()? as u8);
                }
                1..=18 => self.add(code - 1)?,
                19..=162 => {
                    let c = code - 19;
                    let len = c % 16;
                    self.copy(if len == 0 { 0 } else { len + 3 }, c / 16)?;
                }
                163..=234 => {
                    let c = code - 163;
                    self.add(1 + c % 12 / 3)?;
                    self.copy(4 + c % 3, c / 12)?;
                }
                235..=246 => {
                    let c = code - 235;
                    self.add(1 + c % 4)?;
                    self.copy(4, 6 + c / 4)?;
                }
                247..=255 => {
                    self.copy(4, code - 247)?;
                    self.add(1)?;
                }
                _ => return Err(invalid()),
            }
        }
        self.instructions.done()?;
        self.literals.done()?;
        self.addresses.done()
    }
}

pub(crate) fn apply(original: &[u8], delta: &[u8], limit: usize) -> Result<Vec<u8>> {
    if delta.len() > MAX_PATCH || original.len() > MAX_TARGET || limit == 0 || limit > MAX_TARGET {
        return Err(invalid());
    }
    let mut input = Input(delta);
    if input.take(4)? != b"\xd6\xc3\xc4\0" {
        return Err(invalid());
    }
    let flags = input.byte()?;
    if flags & !5 != 0 || (flags & 1 != 0 && input.byte()? != 2) {
        return Err(invalid());
    }
    if flags & 4 != 0 {
        let size = input.size()?;
        if size > 4096 {
            return Err(invalid());
        }
        input.take(size)?;
    }
    let mut streams = [None, None, None];
    let mut out = Vec::new();
    let mut windows = 0;
    while !input.0.is_empty() {
        windows += 1;
        let kind = input.byte()?;
        if windows > 128 || !matches!(kind, 4 | 5) {
            return Err(invalid());
        }
        let source = if kind == 5 {
            let n = input.size()?;
            let off = input.size()?;
            original
                .get(off..off.checked_add(n).ok_or_else(invalid)?)
                .ok_or_else(invalid)?
        } else {
            &[]
        };
        let bytes = input.size()?;
        let mut window = Input(input.take(bytes)?);
        let count = window.size()?;
        let start = out.len();
        if count == 0 || count > MAX_WINDOW || count > limit - start {
            return Err(invalid());
        }
        let mask = window.byte()?;
        if mask > 7 || (flags & 1 == 0 && mask != 0) {
            return Err(invalid());
        }
        let sizes = [window.size()?, window.size()?, window.size()?];
        let checksum = u32::from_be_bytes(window.take(4)?.try_into().map_err(|_| invalid())?);
        let mut sections = [
            Cow::Borrowed(&[][..]),
            Cow::Borrowed(&[][..]),
            Cow::Borrowed(&[][..]),
        ];
        for i in 0..3 {
            sections[i] = section(
                window.take(sizes[i])?,
                mask & (1 << i) != 0,
                &mut streams[i],
            )?;
        }
        window.done()?;
        out.try_reserve(count).map_err(|_| invalid())?;
        Window {
            source,
            target: &mut out,
            start,
            end: start + count,
            literals: Input(&sections[0]),
            instructions: Input(&sections[1]),
            addresses: Input(&sections[2]),
            near: [0; 4],
            next: 0,
            same: [0; 768],
        }
        .decode()?;
        if adler2::adler32_slice(&out[start..]) != checksum {
            return Err(invalid());
        }
    }
    if out.is_empty() {
        return Err(invalid());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn patch() -> Vec<u8> {
        let mut data = b"\xd6\xc3\xc4\0\0\x05\x04\x00\x0f\x0c\x00\x01\x03\x02".to_vec();
        data.extend(adler2::adler32_slice(b"abcd!!!!!!!!").to_be_bytes());
        data.extend([b'!', 20, 2, 23, 0, 8]);
        data
    }
    #[test]
    fn source_literal_and_overlapping_copy() {
        assert_eq!(apply(b"abcd", &patch(), 12).unwrap(), b"abcd!!!!!!!!");
    }
    #[test]
    fn checksum_corruption_truncation_and_size_limit() {
        let data = patch();
        for n in 0..data.len() {
            assert!(apply(b"abcd", &data[..n], 12).is_err());
        }
        assert!(apply(b"abce", &data, 12).is_err());
        assert!(apply(b"abcd", &data, 11).is_err());
        let mut invalid = data.clone();
        invalid[4] = 2;
        assert!(apply(b"abcd", &invalid, 12).is_err());
        let mut invalid = data;
        *invalid.last_mut().unwrap() = 5;
        assert!(apply(b"abcd", &invalid, 12).is_err());
    }
}
