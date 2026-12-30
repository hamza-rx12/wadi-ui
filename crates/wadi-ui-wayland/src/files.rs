//! Lists of files, as applications tell each other about them.

use std::ffi::OsString;
use std::fmt::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// The files in a list with one address on each line. Everything else in it is left out: comments,
/// addresses in the network, and the word with which some file managers begin.
pub(crate) fn read(list: &[u8]) -> Vec<PathBuf> {
    let lines = list.split(|byte| matches!(byte, b'\n' | b'\r'));
    lines.filter_map(path).collect()
}

/// The other addresses in it, one on each line, as a text.
pub(crate) fn read_others(list: &[u8]) -> Vec<u8> {
    let lines = list.split(|byte| matches!(byte, b'\n' | b'\r'));
    let is_address = |line: &&[u8]| !line.starts_with(b"#") && line.contains(&b':');
    let others: Vec<_> = lines.filter(is_address).collect();
    others.join(&b'\n')
}

fn path(address: &[u8]) -> Option<PathBuf> {
    let (scheme, rest) = address.split_at_checked(5)?;
    if !scheme.eq_ignore_ascii_case(b"file:") {
        return None;
    }
    // The part between two and three slashes is a computer, and only this one counts.
    let path = match rest.strip_prefix(b"//") {
        Some(rest) => rest.strip_prefix(b"localhost").unwrap_or(rest),
        None => rest,
    };
    let is_usable = path.starts_with(b"/") && !path.starts_with(b"//");
    let path = decode(path).filter(|path| is_usable && !path.contains(&0))?;
    Some(OsString::from_vec(path).into())
}

/// Puts the bytes back that were written as numbers. `None` if one of these is wrong.
fn decode(path: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.iter();
    while let Some(byte) = rest.next() {
        bytes.push(match byte {
            b'%' => {
                let mut digit = || char::from(*rest.next()?).to_digit(16);
                u8::try_from(digit()? * 16 + digit()?).ok()?
            }
            byte => *byte,
        });
    }
    Some(bytes)
}

/// The address of a file. `None` if its path does not start at the root.
fn address(path: &Path) -> Option<String> {
    let mut address = path.is_absolute().then(|| "file://".to_owned())?;
    for byte in path.as_os_str().as_bytes() {
        match byte {
            b'/' | b'-' | b'.' | b'_' | b'~' => address.push(char::from(*byte)),
            byte if byte.is_ascii_alphanumeric() => address.push(char::from(*byte)),
            byte => write!(address, "%{byte:02X}").ok()?,
        }
    }
    Some(address)
}

/// A list for every application.
pub(crate) fn write(paths: &[PathBuf]) -> Vec<u8> {
    let lines = paths.iter().filter_map(|path| address(path));
    lines
        .flat_map(|line| (line + "\r\n").into_bytes())
        .collect()
}

/// A list for the file managers that want to know whether the files are copied or moved.
pub(crate) fn write_to_copy(paths: &[PathBuf]) -> Vec<u8> {
    let addresses = paths.iter().filter_map(|path| address(path));
    let lines: Vec<_> = std::iter::once("copy".to_owned())
        .chain(addresses)
        .collect();
    lines.join("\n").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_comes_back_as_it_was() {
        let strange = OsString::from_vec(b"/not \xff text".to_vec());
        let paths: Vec<PathBuf> = vec![
            "/home/somebody/a picture.png".into(),
            "/100%/#1?.txt".into(),
            "/ملاحظات/你好 😀".into(),
            "/a\nb".into(),
            strange.into(),
        ];
        assert_eq!(read(&write(&paths)), paths);
        assert_eq!(read(&write_to_copy(&paths)), paths);
        let written = String::from_utf8(write(&paths[..2])).unwrap();
        let expected = "file:///home/somebody/a%20picture.png\r\nfile:///100%25/%231%3F.txt\r\n";
        assert_eq!(written, expected);
        // Nobody else knows from where this one counts.
        assert_eq!(write(&["a.txt".into()]), b"");
    }

    #[test]
    fn only_files_of_this_computer_are_read() {
        let list = b"# a comment\r\nfile:///a\r\nhttps://example.org/b\r\nfile://localhost/c\r\n\
            file://elsewhere/d\r\nFILE:/e\nfile:f\nfile:////g\nfile:///%zz\nfile:///%\nfile:///h%00\n\
            file://\nfile:\n/i\n\xff\xfe\n";
        let paths: Vec<_> = ["/a", "/c", "/e"].iter().map(PathBuf::from).collect();
        assert_eq!(read(list), paths);
        assert!(read(b"").is_empty());
        let links = b"# a comment\r\nhttps://example.org/a%20b\r\n\r\nmailto:a@example.org\r\ncopy";
        let expected = b"https://example.org/a%20b\nmailto:a@example.org";
        assert_eq!(read_others(links), expected);
    }
}
