//! What is inside a library file of Linux: its functions, the libraries that it needs, and whether
//! this program can load it. `dll.rs` has the same for Windows.

use crate::dll::Problem;
use std::path::Path;

const X86_64: u16 = 62;
const ARM_64: u16 = 183;

pub struct Image {
    data: Vec<u8>,
    kind: Kind,
}

enum Kind {
    /// Address, size and place in the file of the parts that get loaded, and the table that says
    /// where everything else is.
    Usable { parts: Vec<(u64, u64, u64)>, table: Vec<(u64, u64)> },
    /// Why no program of this kind can load the file.
    Unusable(String, String),
}

impl Image {
    pub fn read(path: &Path) -> Option<Image> {
        if !cfg!(target_os = "linux") {
            return None;
        }
        let data = std::fs::read(path).ok()?;
        let mut image = Image { data, kind: Kind::Usable { parts: vec![], table: vec![] } };
        image.kind = image.look();
        Some(image)
    }

    fn look(&self) -> Kind {
        let no = |what: &str, help: &str| Kind::Unusable(what.to_string(), help.to_string());
        let own = if cfg!(target_arch = "aarch64") { ARM_64 } else { X86_64 };
        let bits = |m| match m {
            3 => "32-bit programs",
            X86_64 => "64-bit programs",
            ARM_64 => "computers with an ARM processor",
            _ => "another kind of computer",
        };
        let this = format!("Fire needs the one for {}", bits(own));
        match self.data.get(..4) {
            Some(b"\x7fELF") => {}
            Some([b'M', b'Z', ..]) => return no("is for Windows", "take the one for Linux, or build it here"),
            Some(b"\xcf\xfa\xed\xfe" | b"\xca\xfe\xba\xbe") => return no("is for Macs", "take the one for Linux, or build it here"),
            _ => return no("isn't a library", "a library of Linux ends in `.so` and is made by a compiler"),
        }
        let damaged = || no("is damaged", "copy or build it again");
        let (Some(machine), Some(class)) = (self.u16(18), self.data.get(4)) else { return damaged() };
        // The first number says 32 or 64 bits.
        if *class != 2 || machine != own {
            return no(&format!("is for {}", bits(machine)), &this);
        }
        self.tables().unwrap_or_else(damaged)
    }

    fn tables(&self) -> Option<Kind> {
        const LOADED: u32 = 1;
        const TABLE: u32 = 2;
        let (start, size, count) = (self.u64(32)? as usize, self.u16(54)? as usize, self.u16(56)? as usize);
        let (mut parts, mut table) = (vec![], vec![]);
        for i in 0..count {
            let at = start.checked_add(i * size)?;
            let (file, address, len) = (self.u64(at + 8)?, self.u64(at + 16)?, self.u64(at + 32)?);
            match self.u32(at)? {
                LOADED => parts.push((address, len, file)),
                TABLE => {
                    for k in 0..len as usize / 16 {
                        let at = (file as usize).checked_add(k * 16)?;
                        let entry = (self.u64(at)?, self.u64(at + 8)?);
                        if entry.0 == 0 {
                            break;
                        }
                        table.push(entry);
                    }
                }
                _ => {}
            }
        }
        Some(Kind::Usable { parts, table })
    }

    fn u16(&self, at: usize) -> Option<u16> {
        Some(u16::from_le_bytes(self.data.get(at..at.checked_add(2)?)?.try_into().ok()?))
    }

    fn u32(&self, at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.data.get(at..at.checked_add(4)?)?.try_into().ok()?))
    }

    fn u64(&self, at: usize) -> Option<u64> {
        Some(u64::from_le_bytes(self.data.get(at..at.checked_add(8)?)?.try_into().ok()?))
    }

    /// Where the thing with this number in the table is in the file.
    fn place(&self, number: u64) -> Option<usize> {
        let Kind::Usable { parts, .. } = &self.kind else { return None };
        let address = self.values(number).next()?;
        let (start, _, file) = parts.iter().find(|(s, size, _)| address >= *s && address - s < *size)?;
        usize::try_from((address - start).checked_add(*file)?).ok()
    }

    fn values(&self, number: u64) -> impl Iterator<Item = u64> + '_ {
        let table = match &self.kind {
            Kind::Usable { table, .. } => &table[..],
            Kind::Unusable(..) => &[],
        };
        table.iter().filter(move |t| t.0 == number).map(|t| t.1)
    }

    fn text(&self, at: u64) -> Option<String> {
        const TEXTS: u64 = 5;
        let rest = self.data.get(self.place(TEXTS)?.checked_add(at as usize)?..)?;
        let end = rest.iter().position(|b| *b == 0)?;
        Some(String::from_utf8_lossy(&rest[..end]).into_owned())
    }

    /// The names of all functions, in order.
    pub fn exports(&self) -> Vec<String> {
        let mut names = self.functions().unwrap_or_default();
        names.sort_unstable();
        names.dedup();
        names
    }

    fn functions(&self) -> Option<Vec<String>> {
        const SYMBOLS: u64 = 6;
        const FUNCTION: u8 = 2;
        // Chosen when the library is loaded, depending on the processor.
        const CHOSEN: u8 = 10;
        let start = self.place(SYMBOLS)?;
        let mut names = vec![];
        for i in 0..self.count()? {
            let at = start.checked_add(i.checked_mul(24)?)?;
            let Some(name) = self.u32(at) else { break };
            let info = *self.data.get(at + 4)?;
            let is_here = self.u16(at + 6)? != 0;
            let is_public = matches!(info >> 4, 1 | 2 | 10);
            if is_here && is_public && matches!(info & 15, FUNCTION | CHOSEN) {
                names.extend(self.text(name as u64));
            }
        }
        Some(names)
    }

    /// How many symbols there are. Only the tables for looking them up by name tell that.
    fn count(&self) -> Option<usize> {
        const HASH: u64 = 4;
        const NEW_HASH: u64 = 0x6fff_fef5;
        if let Some(at) = self.place(HASH) {
            return Some(self.u32(at + 4)? as usize);
        }
        let at = self.place(NEW_HASH)?;
        let (buckets, first, filter) = (self.u32(at)? as usize, self.u32(at + 4)? as usize, self.u32(at + 8)? as usize);
        let starts = at + 16 + filter.checked_mul(8)?;
        let mut last = 0;
        for i in 0..buckets {
            last = last.max(self.u32(starts + i * 4)? as usize);
        }
        if last < first {
            return Some(first);
        }
        // The last one of a chain is odd.
        let chains = starts + buckets * 4;
        while self.u32(chains + (last - first) * 4)? & 1 == 0 {
            last += 1;
        }
        Some(last + 1)
    }

    /// The names of the libraries that this one needs.
    pub fn imports(&self) -> Vec<String> {
        const NEEDED: u64 = 1;
        self.values(NEEDED).filter_map(|at| self.text(at)).collect()
    }

    pub fn unusable(&self, path: &Path) -> Option<Problem> {
        let Kind::Unusable(what, help) = &self.kind else { return None };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        Some(Problem { msg: format!("{name} {what}"), help: help.clone() })
    }
}
