use std::io::{self, Read, Seek, SeekFrom};

const HEADER: usize = 12;
const RECORD: usize = 16;
const COLLECTION: &[u8; 4] = b"ttcf";

pub(super) fn face_count(input: &mut (impl Read + Seek), length: u64) -> io::Result<u32> {
    let mut header = [0; HEADER];
    read_at(input, 0, &mut header)?;
    if !header.starts_with(COLLECTION) {
        return Ok(1);
    }
    let count = field(&header[8..]);
    if count == 0 || count > 4096 || HEADER as u64 + u64::from(count) * 4 > length {
        return Err(invalid("invalid font collection face count"));
    }
    Ok(count)
}

#[derive(Clone, Copy)]
struct Table {
    tag: [u8; 4],
    offset: u32,
    length: u32,
}

pub(super) struct Directory {
    header: [u8; HEADER],
    records: Vec<u8>,
    tables: Vec<Table>,
    collection: bool,
}

impl Directory {
    pub(super) fn read(
        input: &mut (impl Read + Seek),
        length: u64,
        index: u32,
    ) -> io::Result<Self> {
        let mut header = [0; HEADER];
        read_at(input, 0, &mut header)?;
        let collection = header.starts_with(COLLECTION);
        if collection {
            let count = field(&header[8..]);
            let end = HEADER as u64 + u64::from(count) * 4;
            if index >= count || end > length {
                return Err(invalid("invalid font collection index"));
            }
            let mut offset = [0; 4];
            read_at(input, HEADER as u64 + u64::from(index) * 4, &mut offset)?;
            let offset = u64::from(u32::from_be_bytes(offset));
            if offset < end {
                return Err(invalid("invalid font collection directory offset"));
            }
            read_at(input, offset, &mut header)?;
        } else if index != 0 {
            return Err(invalid("standalone fonts have index zero"));
        }
        if !matches!(&header[..4], b"\0\x01\0\0" | b"true" | b"OTTO") {
            return Err(invalid("invalid SFNT header"));
        }
        let count = usize::from(u16::from_be_bytes([header[4], header[5]]));
        let mut records = vec![0; count * RECORD];
        input.read_exact(&mut records)?;
        let tables = records
            .as_chunks::<RECORD>()
            .0
            .iter()
            .map(|record| Table {
                tag: record[..4].try_into().expect("tag field"),
                offset: field(&record[8..]),
                length: field(&record[12..]),
            })
            .collect();
        Ok(Self {
            header,
            records,
            tables,
            collection,
        })
    }

    pub(super) fn fingerprint(&self, digest: &mut impl sha2::Digest) {
        digest.update(self.header);
        digest.update(&self.records);
    }

    pub(super) fn metadata<T>(
        &self,
        input: &mut (impl Read + Seek),
        length: u64,
        inspect: impl FnOnce(ttf_parser::Face<'_>, &mut dyn FnMut() -> io::Result<bool>) -> T,
    ) -> io::Result<T> {
        let mut table = |tag, max| {
            let Some(record) = self
                .tables
                .iter()
                .rev()
                .find(|record| record.tag == tag)
                .filter(|record| record.in_bounds(length))
            else {
                return Ok::<_, io::Error>(Vec::new());
            };
            let mut bytes = vec![0; (record.length as usize).min(max)];
            read_at(input, u64::from(record.offset), &mut bytes)?;
            Ok(bytes)
        };
        let head = table(*b"head", 54)?;
        let hhea = table(*b"hhea", 36)?;
        let maxp = table(*b"maxp", 32)?;
        let os2 = table(*b"OS/2", 100)?;
        // The name table uses 16-bit string storage offsets and lengths.
        // Include the largest possible header (name and language-tag records).
        let name = table(*b"name", 8 + 18 * usize::from(u16::MAX))?;
        let parsed = ttf_parser::Face::from_raw_tables(ttf_parser::RawFaceTables {
            head: &head,
            hhea: &hhea,
            maxp: &maxp,
            os2: Some(&os2),
            name: Some(&name),
            ..Default::default()
        })
        .map_err(|error| invalid(&error.to_string()))?;
        let mut has_cjk = || {
            // Only read large pan-Unicode CJK cmap tables when the name table does not
            // already identify a Simplified Chinese face.
            let cmap = table(*b"cmap", 4 * 1024 * 1024)?;
            if cmap.is_empty() {
                return Ok(false);
            }
            let with_cmap = ttf_parser::Face::from_raw_tables(ttf_parser::RawFaceTables {
                head: &head,
                hhea: &hhea,
                maxp: &maxp,
                cmap: Some(&cmap),
                ..Default::default()
            })
            .map_err(|error| invalid(&error.to_string()))?;
            Ok(['中', '国', '體', '汉', '語']
                .into_iter()
                .filter(|&character| with_cmap.glyph_index(character).is_some())
                .count()
                >= 2)
        };
        Ok(inspect(parsed, &mut has_cjk))
    }

    pub(super) fn load(self, input: &mut (impl Read + Seek), length: u64) -> io::Result<Vec<u8>> {
        if self.collection {
            return self.extract(input, length);
        }
        let length = usize::try_from(length).map_err(|_| invalid("font exceeds address space"))?;
        let mut bytes = vec![0; length];
        read_at(input, 0, &mut bytes)?;
        Ok(bytes)
    }

    fn extract(self, input: &mut (impl Read + Seek), length: u64) -> io::Result<Vec<u8>> {
        let mut tables = self.tables;
        // A signature for the original file is invalid after rewriting its directory.
        // Match ttf-parser's handling of optional records that point outside the file.
        tables.retain(|table| table.tag != *b"DSIG" && table.in_bounds(length));
        tables.sort_by_key(|table| table.tag);
        let count = tables.len();
        if !(1..4096).contains(&count) {
            return Err(invalid("invalid SFNT table count"));
        }
        let directory_end = HEADER + count * RECORD;
        let size = tables
            .iter()
            .try_fold(directory_end as u64, |total, table| {
                total.checked_add(u64::from(table.length).next_multiple_of(4))
            })
            .filter(|&size| {
                size <= length.saturating_add(directory_end as u64 + count as u64 * 3)
                    && size <= u64::from(u32::MAX)
            })
            .and_then(|size| usize::try_from(size).ok())
            .ok_or_else(|| invalid("invalid extracted SFNT size"))?;

        let mut bytes = vec![0; size];
        bytes[..4].copy_from_slice(&self.header[..4]);
        let selector = count.ilog2() as u16;
        let search = 16u16 << selector;
        for (field, value) in bytes[4..HEADER].as_chunks_mut::<2>().0.iter_mut().zip([
            count as u16,
            search,
            selector,
            (count * RECORD) as u16 - search,
        ]) {
            field.copy_from_slice(&value.to_be_bytes());
        }

        let mut offset = directory_end;
        let mut head = None;
        let mut sum = 0u32;
        for (i, table) in tables.into_iter().enumerate() {
            let end = offset + table.length as usize;
            let padded_end = end.next_multiple_of(4);
            read_at(input, u64::from(table.offset), &mut bytes[offset..end])?;
            if table.tag == *b"head" && table.length >= 12 {
                bytes[offset + 8..offset + 12].fill(0);
                head = Some(offset + 8);
            }
            let checksum = checksum(&bytes[offset..padded_end]);
            sum = sum.wrapping_add(checksum);
            let start = HEADER + i * RECORD;
            bytes[start..start + 4].copy_from_slice(&table.tag);
            bytes[start + 4..start + 8].copy_from_slice(&checksum.to_be_bytes());
            bytes[start + 8..start + 12].copy_from_slice(&(offset as u32).to_be_bytes());
            bytes[start + 12..start + RECORD].copy_from_slice(&table.length.to_be_bytes());
            offset = padded_end;
        }
        if let Some(head) = head {
            sum = sum.wrapping_add(checksum(&bytes[..directory_end]));
            bytes[head..head + 4].copy_from_slice(&0xB1B0_AFBAu32.wrapping_sub(sum).to_be_bytes());
        }
        Ok(bytes)
    }
}

impl Table {
    fn in_bounds(self, length: u64) -> bool {
        u64::from(self.offset) + u64::from(self.length) <= length
    }
}

pub(super) fn is_collection(bytes: &[u8]) -> bool {
    bytes.starts_with(COLLECTION)
}

fn read_at(input: &mut (impl Read + Seek), offset: u64, bytes: &mut [u8]) -> io::Result<()> {
    input.seek(SeekFrom::Start(offset))?;
    input.read_exact(bytes)
}

fn field(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes[..4].try_into().expect("SFNT u32 field"))
}

fn checksum(bytes: &[u8]) -> u32 {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(u32::from_be_bytes)
        .fold(0, u32::wrapping_add)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}
