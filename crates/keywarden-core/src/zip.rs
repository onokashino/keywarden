//! Чтение ZIP-архивов экспорта (1Password .1pux, Proton Pass): только то, что нужно импорту.
//! Методы stored и deflate; ZIP64, многотомные и зашифрованные архивы не читаются.
//! Размеры берутся из центрального каталога: локальные заголовки при потоковой записи
//! (client-zip у Proton) пишут нули.

use flate2::read::DeflateDecoder;
use std::io::Read;

/// Один файл архива распаковывается не больше чем во столько байт (защита от ZIP-бомб).
const MAX_FILE: u64 = 256 << 20;
/// Все файлы архива вместе, по размерам из каталога.
const MAX_TOTAL: u64 = 1 << 30;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ZipError {
    #[error("{}", crate::tr!("файл не похож на ZIP-архив"))]
    NotZip,
    #[error("{}", crate::tr!("ZIP-архив повреждён"))]
    Corrupt,
    #[error("{}", crate::tr!("ZIP64 и многотомные архивы не поддерживаются"))]
    Zip64,
    #[error("{}", crate::tr!("файл «{name}» в архиве зашифрован", name = .0))]
    Encrypted(String),
    #[error(
        "{}",
        crate::tr!("файл «{name}» в архиве сжат неподдерживаемым методом {method}", name = .0, method = .1)
    )]
    Method(String, u16),
    #[error("{}", crate::tr!("файл «{name}» в архиве слишком большой", name = .0))]
    TooLarge(String),
}

struct File {
    name: String,
    flags: u16,
    method: u16,
    crc: u32,
    packed: usize,
    size: u64,
    offset: usize,
}

pub struct Zip<'a> {
    data: &'a [u8],
    files: Vec<File>,
}

/// Начинается ли файл как ZIP (локальный заголовок или пустой архив).
pub fn is_zip(data: &[u8]) -> bool {
    data.starts_with(b"PK\x03\x04") || data.starts_with(b"PK\x05\x06")
}

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

impl<'a> Zip<'a> {
    pub fn open(data: &'a [u8]) -> Result<Self, ZipError> {
        // конец центрального каталога: 22 байта и комментарий до 64 КиБ в самом конце
        let last = data.len().checked_sub(22).ok_or(ZipError::NotZip)?;
        let eocd = (last.saturating_sub(0xFFFF)..=last)
            .rev()
            .find(|&i| data[i..].starts_with(b"PK\x05\x06"))
            .ok_or(ZipError::NotZip)?;
        if eocd >= 20 && data[eocd - 20..].starts_with(b"PK\x06\x07") {
            return Err(ZipError::Zip64);
        }
        let field = |at: usize| u16_at(data, eocd + at).ok_or(ZipError::Corrupt);
        let (disk, cd_disk, on_disk, count) = (field(4)?, field(6)?, field(8)?, field(10)?);
        let cd_offset = u32_at(data, eocd + 16).ok_or(ZipError::Corrupt)?;
        if disk != 0 || cd_disk != 0 || on_disk != count {
            return Err(ZipError::Zip64);
        }
        if count == u16::MAX || cd_offset == u32::MAX {
            return Err(ZipError::Zip64);
        }
        let mut at = cd_offset as usize;
        let mut files = Vec::with_capacity(count as usize);
        let mut total = 0u64;
        for _ in 0..count {
            if !data.get(at..).is_some_and(|d| d.starts_with(b"PK\x01\x02")) {
                return Err(ZipError::Corrupt);
            }
            let u16f = |off: usize| u16_at(data, at + off).ok_or(ZipError::Corrupt);
            let u32f = |off: usize| u32_at(data, at + off).ok_or(ZipError::Corrupt);
            let (flags, method, crc) = (u16f(8)?, u16f(10)?, u32f(16)?);
            let (packed, size, offset) = (u32f(20)?, u32f(24)?, u32f(42)?);
            if [packed, size, offset].contains(&u32::MAX) {
                return Err(ZipError::Zip64);
            }
            let (n, m, k) = (u16f(28)? as usize, u16f(30)? as usize, u16f(32)? as usize);
            let name = data.get(at + 46..at + 46 + n).ok_or(ZipError::Corrupt)?;
            let name = String::from_utf8_lossy(name).into_owned();
            total += size as u64;
            if total > MAX_TOTAL {
                return Err(ZipError::TooLarge(name));
            }
            files.push(File {
                name,
                flags,
                method,
                crc,
                packed: packed as usize,
                size: size as u64,
                offset: offset as usize,
            });
            at += 46 + n + m + k;
        }
        Ok(Self { data, files })
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(|f| f.name.as_str())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.files.iter().any(|f| f.name == name)
    }

    /// Содержимое файла; `None`, если в архиве такого нет.
    pub fn read(&self, name: &str) -> Result<Option<Vec<u8>>, ZipError> {
        let Some(f) = self.files.iter().find(|f| f.name == name) else {
            return Ok(None);
        };
        if f.flags & 1 != 0 {
            return Err(ZipError::Encrypted(f.name.clone()));
        }
        if f.size > MAX_FILE {
            return Err(ZipError::TooLarge(f.name.clone()));
        }
        let h = f.offset;
        if !self
            .data
            .get(h..)
            .is_some_and(|d| d.starts_with(b"PK\x03\x04"))
        {
            return Err(ZipError::Corrupt);
        }
        let n = u16_at(self.data, h + 26).ok_or(ZipError::Corrupt)? as usize;
        let m = u16_at(self.data, h + 28).ok_or(ZipError::Corrupt)? as usize;
        let start = h + 30 + n + m;
        let packed = start
            .checked_add(f.packed)
            .and_then(|end| self.data.get(start..end))
            .ok_or(ZipError::Corrupt)?;
        let out = match f.method {
            0 => packed.to_vec(),
            8 => {
                let mut out = Vec::new();
                // на байт больше заявленного: так видно и обман в каталоге, и бомбу
                DeflateDecoder::new(packed)
                    .take(f.size + 1)
                    .read_to_end(&mut out)
                    .map_err(|_| ZipError::Corrupt)?;
                out
            }
            other => return Err(ZipError::Method(f.name.clone(), other)),
        };
        let mut crc = flate2::Crc::new();
        crc.update(&out);
        if out.len() as u64 != f.size || crc.sum() != f.crc {
            return Err(ZipError::Corrupt);
        }
        Ok(Some(out))
    }
}

/// Архив для тестов импорта: (имя, содержимое, сжать ли deflate).
#[cfg(test)]
pub(crate) fn build(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
    use std::io::Write;
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for (name, data, deflate) in files {
        let packed = if *deflate {
            let mut enc =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            enc.write_all(data).unwrap();
            enc.finish().unwrap()
        } else {
            data.to_vec()
        };
        let mut crc = flate2::Crc::new();
        crc.update(data);
        let method: u16 = if *deflate { 8 } else { 0 };
        let common = |v: &mut Vec<u8>| {
            v.extend_from_slice(&20u16.to_le_bytes()); // версия для распаковки
            v.extend_from_slice(&0x0800u16.to_le_bytes()); // имена в UTF-8
            v.extend_from_slice(&method.to_le_bytes());
            v.extend_from_slice(&[0; 4]); // время и дата
            v.extend_from_slice(&crc.sum().to_le_bytes());
            v.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            v.extend_from_slice(&(data.len() as u32).to_le_bytes());
            v.extend_from_slice(&(name.len() as u16).to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes());
        };
        let offset = out.len() as u32;
        out.extend_from_slice(b"PK\x03\x04");
        common(&mut out);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&packed);
        dir.extend_from_slice(b"PK\x01\x02");
        dir.extend_from_slice(&20u16.to_le_bytes());
        common(&mut dir);
        dir.extend_from_slice(&[0; 6]); // комментарий, диск, внутренние атрибуты
        dir.extend_from_slice(&[0; 4]); // внешние атрибуты
        dir.extend_from_slice(&offset.to_le_bytes());
        dir.extend_from_slice(name.as_bytes());
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&dir);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(dir.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_stored_and_deflated() {
        let big = "строка ".repeat(1000);
        let zip = build(&[
            ("a.txt", b"hello", false),
            ("dir/b.txt", big.as_bytes(), true),
        ]);
        assert!(is_zip(&zip));
        let z = Zip::open(&zip).unwrap();
        assert_eq!(z.names().collect::<Vec<_>>(), ["a.txt", "dir/b.txt"]);
        assert_eq!(z.read("a.txt").unwrap().unwrap(), b"hello");
        assert_eq!(z.read("dir/b.txt").unwrap().unwrap(), big.as_bytes());
        assert_eq!(z.read("нет").unwrap(), None);
    }

    /// Архив, собранный Info-ZIP (`zip -X`): stored и deflate, с комментарием в конце.
    #[test]
    fn reads_info_zip_archive() {
        let data = include_bytes!("../tests/fixtures/import/info-zip.zip");
        let z = Zip::open(data).unwrap();
        assert_eq!(z.read("stored.txt").unwrap().unwrap(), b"stored\n");
        let text = String::from_utf8(z.read("deflated.txt").unwrap().unwrap()).unwrap();
        assert!(text.starts_with("deflated deflated"), "{text}");
    }

    #[test]
    fn rejects_broken_and_unsupported() {
        assert_eq!(
            Zip::open(b"not a zip at all, just text").err(),
            Some(ZipError::NotZip)
        );
        let good = build(&[("a.txt", b"hello hello hello", true)]);

        // испорченные данные: CRC не сходится или deflate не распаковывается
        let mut bad = good.clone();
        bad[30 + 5] ^= 0xFF;
        assert_eq!(
            Zip::open(&bad).unwrap().read("a.txt"),
            Err(ZipError::Corrupt)
        );

        // флаг шифрования в каталоге
        let cd = good.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        let mut enc = good.clone();
        enc[cd + 8] |= 1;
        assert!(matches!(
            Zip::open(&enc).unwrap().read("a.txt"),
            Err(ZipError::Encrypted(_))
        ));

        // метод bzip2
        let mut method = good.clone();
        method[cd + 10] = 12;
        assert!(matches!(
            Zip::open(&method).unwrap().read("a.txt"),
            Err(ZipError::Method(_, 12))
        ));

        // каталог занижает размер: распаковка больше заявленного не идёт
        let mut bomb = good.clone();
        bomb[cd + 24..cd + 28].copy_from_slice(&3u32.to_le_bytes());
        assert_eq!(
            Zip::open(&bomb).unwrap().read("a.txt"),
            Err(ZipError::Corrupt)
        );

        // каталог заявляет гигантский размер
        let mut huge = good.clone();
        huge[cd + 24..cd + 28].copy_from_slice(&(512u32 << 20).to_le_bytes());
        assert!(matches!(
            Zip::open(&huge).unwrap().read("a.txt"),
            Err(ZipError::TooLarge(_))
        ));

        // ZIP64: размеры 0xFFFFFFFF
        let mut z64 = good.clone();
        z64[cd + 20..cd + 24].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(Zip::open(&z64).err(), Some(ZipError::Zip64));
    }
}
