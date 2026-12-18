//! DEFLATE (RFC 1951) / zlib (RFC 1950) decoder. Used by the PNG importer.
//! Straightforward canonical-Huffman implementation; load-time only.

struct Bits<'a> {
    d: &'a [u8],
    pos: usize,
    bit: u32,
    nbits: u32,
}

impl<'a> Bits<'a> {
    fn new(d: &'a [u8]) -> Self {
        Self { d, pos: 0, bit: 0, nbits: 0 }
    }
    fn need(&mut self, n: u32) -> Result<(), String> {
        while self.nbits < n {
            let b = *self.d.get(self.pos).ok_or("deflate: unexpected end of data")?;
            self.pos += 1;
            self.bit |= (b as u32) << self.nbits;
            self.nbits += 8;
        }
        Ok(())
    }
    fn get(&mut self, n: u32) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.need(n)?;
        let v = self.bit & ((1u32 << n) - 1);
        self.bit >>= n;
        self.nbits -= n;
        Ok(v)
    }
    fn align(&mut self) {
        self.bit = 0;
        self.nbits = 0;
    }
}

/// Canonical Huffman table: counts per length + symbols sorted by code.
struct Huff {
    count: [u16; 16],
    sym: Vec<u16>,
}

impl Huff {
    fn new(lengths: &[u8]) -> Result<Self, String> {
        let mut count = [0u16; 16];
        for &l in lengths {
            count[l as usize] += 1;
        }
        count[0] = 0;
        let mut offs = [0u16; 16];
        for i in 1..16 {
            offs[i] = offs[i - 1] + count[i - 1];
        }
        let mut sym = vec![0u16; lengths.len()];
        for (s, &l) in lengths.iter().enumerate() {
            if l != 0 {
                sym[offs[l as usize] as usize] = s as u16;
                offs[l as usize] += 1;
            }
        }
        Ok(Self { count, sym })
    }

    fn decode(&self, b: &mut Bits) -> Result<u16, String> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= b.get(1)? as i32;
            let c = self.count[len] as i32;
            if code - c < first {
                return Ok(self.sym[(index + (code - first)) as usize]);
            }
            index += c;
            first += c;
            first <<= 1;
            code <<= 1;
        }
        Err("deflate: bad Huffman code".into())
    }
}

const LBASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEXT: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DBASE: [u16; 30] = [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];
const DEXT: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

/// Decode a raw DEFLATE stream.
pub fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(data.len() * 4);
    let mut b = Bits::new(data);
    loop {
        let last = b.get(1)?;
        match b.get(2)? {
            0 => {
                b.align();
                let p = b.pos;
                if p + 4 > data.len() {
                    return Err("deflate: truncated stored block".into());
                }
                let len = u16::from_le_bytes([data[p], data[p + 1]]) as usize;
                let nlen = u16::from_le_bytes([data[p + 2], data[p + 3]]) as usize;
                if len != !nlen & 0xffff {
                    return Err("deflate: stored length mismatch".into());
                }
                let st = p + 4;
                out.extend_from_slice(data.get(st..st + len).ok_or("deflate: truncated stored block")?);
                b.pos = st + len;
            }
            1 => {
                let mut l = [0u8; 288];
                l[..144].fill(8);
                l[144..256].fill(9);
                l[256..280].fill(7);
                l[280..].fill(8);
                let lit = Huff::new(&l)?;
                let dist = Huff::new(&[5u8; 30])?;
                block(&mut b, &mut out, &lit, &dist)?;
            }
            2 => {
                let hlit = b.get(5)? as usize + 257;
                let hdist = b.get(5)? as usize + 1;
                let hclen = b.get(4)? as usize + 4;
                const ORD: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                let mut cl = [0u8; 19];
                for &o in ORD.iter().take(hclen) {
                    cl[o] = b.get(3)? as u8;
                }
                let clh = Huff::new(&cl)?;
                let mut lens = vec![0u8; hlit + hdist];
                let mut i = 0;
                while i < lens.len() {
                    let s = clh.decode(&mut b)?;
                    match s {
                        0..=15 => {
                            lens[i] = s as u8;
                            i += 1;
                        }
                        16 => {
                            let prev = *lens.get(i.wrapping_sub(1)).ok_or("deflate: repeat with no previous length")?;
                            for _ in 0..3 + b.get(2)? {
                                *lens.get_mut(i).ok_or("deflate: too many lengths")? = prev;
                                i += 1;
                            }
                        }
                        17 | 18 => {
                            let n = if s == 17 { 3 + b.get(3)? } else { 11 + b.get(7)? };
                            for _ in 0..n {
                                *lens.get_mut(i).ok_or("deflate: too many lengths")? = 0;
                                i += 1;
                            }
                        }
                        _ => return Err("deflate: bad code length symbol".into()),
                    }
                }
                let lit = Huff::new(&lens[..hlit])?;
                let dist = Huff::new(&lens[hlit..])?;
                block(&mut b, &mut out, &lit, &dist)?;
            }
            _ => return Err("deflate: reserved block type".into()),
        }
        if last == 1 {
            return Ok(out);
        }
    }
}

fn block(b: &mut Bits, out: &mut Vec<u8>, lit: &Huff, dist: &Huff) -> Result<(), String> {
    loop {
        let s = lit.decode(b)? as usize;
        match s {
            0..=255 => out.push(s as u8),
            256 => return Ok(()),
            257..=285 => {
                let k = s - 257;
                let len = LBASE[k] as usize + b.get(LEXT[k] as u32)? as usize;
                let ds = dist.decode(b)? as usize;
                if ds >= 30 {
                    return Err("deflate: bad distance symbol".into());
                }
                let d = DBASE[ds] as usize + b.get(DEXT[ds] as u32)? as usize;
                if d > out.len() {
                    return Err("deflate: distance too far back".into());
                }
                let st = out.len() - d;
                for j in 0..len {
                    let c = out[st + j];
                    out.push(c);
                }
            }
            _ => return Err("deflate: bad literal/length symbol".into()),
        }
    }
}

/// Decode a zlib stream (2-byte header, DEFLATE data, Adler-32).
pub fn zlib_decompress(data: &[u8]) -> Result<Vec<u8>, String> {
    if data.len() < 6 {
        return Err("zlib: too short".into());
    }
    let (cmf, flg) = (data[0], data[1]);
    if cmf & 0x0f != 8 || (cmf as u16 * 256 + flg as u16) % 31 != 0 {
        return Err("zlib: bad header".into());
    }
    if flg & 0x20 != 0 {
        return Err("zlib: preset dictionary not supported".into());
    }
    let out = inflate(&data[2..])?;
    let want = u32::from_be_bytes(data[data.len() - 4..].try_into().unwrap_or([0; 4]));
    if adler32(&out) != want {
        return Err("zlib: checksum mismatch".into());
    }
    Ok(out)
}

pub fn adler32(d: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in d.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_block_round_trip() {
        // Our PNG writer emits stored blocks.
        let data: Vec<u8> = (0..70_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let z = crate::png::zlib_stored(&data);
        assert_eq!(zlib_decompress(&z).unwrap(), data);
    }

    #[test]
    fn fixed_huffman_block() {
        // zlib.compress(b"hello hello hello hello") (fixed Huffman, back-references)
        let z = [
            120, 156, 203, 72, 205, 201, 201, 87, 200, 64, 39, 1, 104, 3, 8, 177,
        ];
        assert_eq!(zlib_decompress(&z).unwrap(), b"hello hello hello hello");
    }

    #[test]
    fn dynamic_huffman_block() {
        // Python: zlib.compress(text, 9) chose a dynamic-Huffman block.
        let z = include_bytes!("../testdata/dyn.zlib");
        assert_eq!((z[2] >> 1) & 3, 2, "test data must be a dynamic block");
        assert_eq!(zlib_decompress(z).unwrap(), include_bytes!("../testdata/dyn.bin"));
    }

    #[test]
    fn rejects_garbage() {
        assert!(zlib_decompress(&[0x78, 0x9c, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0]).is_err());
        assert!(zlib_decompress(&[1, 2, 3]).is_err());
    }
}
