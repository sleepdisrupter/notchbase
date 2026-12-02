//! The VERSIONINFO resource: the name, description, version and copyright Windows shows in a file's Properties and
//! in Task Manager. Written by hand like the icon, laid out the way rc.exe and llvm-rc lay it out.

const SIGNATURE: u32 = 0xFEEF_04BD;
const STRUCT_VERSION: u32 = 0x0001_0000;
const FLAGS_MASK: u32 = 0x3F;
const OS_NT_WINDOWS32: u32 = 0x0004_0004;
const TYPE_APP: u32 = 1;
/// US English, Unicode: the one string table there is, and the translation that points at it.
const TABLE: &str = "040904B0";
const LANGUAGE: u16 = 0x0409;
const CODE_PAGE: u16 = 1200;

enum Value {
    None,
    Binary(Vec<u8>),
    Text(String),
}

struct Block {
    key: &'static str,
    value: Value,
    children: Vec<Block>,
}

impl Block {
    fn group(key: &'static str, children: Vec<Block>) -> Self {
        Self { key, value: Value::None, children }
    }

    /// Every block starts on a 4 byte boundary and its length leaves out the padding after it.
    fn write(&self, out: &mut Vec<u8>) {
        let start = out.len();
        let (value_len, kind) = match &self.value {
            Value::None => (0, 1),
            Value::Binary(bytes) => (bytes.len(), 0),
            Value::Text(text) => (text.encode_utf16().count() + 1, 1),
        };
        out.extend([0, 0]);
        out.extend((value_len as u16).to_le_bytes());
        out.extend((kind as u16).to_le_bytes());
        wide(out, self.key);
        align(out);
        match &self.value {
            Value::None => {}
            Value::Binary(bytes) => out.extend(bytes),
            Value::Text(text) => wide(out, text),
        }
        for child in &self.children {
            align(out);
            child.write(out);
        }
        let len = (out.len() - start) as u16;
        out[start..start + 2].copy_from_slice(&len.to_le_bytes());
    }
}

/// The resource's data, for a version given as four numbers and the strings shown beside it.
pub(crate) fn version_info(version: [u16; 4], strings: &[(&'static str, String)]) -> Vec<u8> {
    let strings = strings.iter().map(|(key, text)| Block { key, value: Value::Text(text.clone()), children: vec![] });
    let table = Block::group(TABLE, strings.collect());
    let translation = [LANGUAGE.to_le_bytes(), CODE_PAGE.to_le_bytes()].concat();
    let var = Block { key: "Translation", value: Value::Binary(translation), children: vec![] };
    let root = Block {
        key: "VS_VERSION_INFO",
        value: Value::Binary(fixed(version)),
        children: vec![Block::group("StringFileInfo", vec![table]), Block::group("VarFileInfo", vec![var])],
    };
    let mut out = Vec::new();
    root.write(&mut out);
    out
}

/// VS_FIXEDFILEINFO, with the same number for the file and the product.
fn fixed(version: [u16; 4]) -> Vec<u8> {
    let high = (u32::from(version[0]) << 16) | u32::from(version[1]);
    let low = (u32::from(version[2]) << 16) | u32::from(version[3]);
    let words = [SIGNATURE, STRUCT_VERSION, high, low, high, low, FLAGS_MASK, 0, OS_NT_WINDOWS32, TYPE_APP, 0, 0, 0];
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn wide(out: &mut Vec<u8>, text: &str) {
    out.extend(text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
}

fn align(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `llvm-rc` writes for 0.36.0 with CompanyName and FileDescription both "notchbase".
    const LLVM_RC: &str = "4c 01 34 00 00 00 56 00 53 00 5f 00 56 00 45 00 52 00 53 00 49 00 4f 00 4e 00 5f 00 49 00 \
        4e 00 46 00 4f 00 00 00 00 00 bd 04 ef fe 00 00 01 00 24 00 00 00 00 00 00 00 24 00 00 00 00 00 00 00 3f 00 00 \
        00 00 00 00 00 04 00 04 00 01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 ac 00 00 00 01 00 53 00 74 00 72 00 \
        69 00 6e 00 67 00 46 00 69 00 6c 00 65 00 49 00 6e 00 66 00 6f 00 00 00 88 00 00 00 01 00 30 00 34 00 30 00 39 \
        00 30 00 34 00 42 00 30 00 00 00 34 00 0a 00 01 00 43 00 6f 00 6d 00 70 00 61 00 6e 00 79 00 4e 00 61 00 6d 00 \
        65 00 00 00 00 00 6e 00 6f 00 74 00 63 00 68 00 62 00 61 00 73 00 65 00 00 00 3c 00 0a 00 01 00 46 00 69 00 6c \
        00 65 00 44 00 65 00 73 00 63 00 72 00 69 00 70 00 74 00 69 00 6f 00 6e 00 00 00 00 00 6e 00 6f 00 74 00 63 00 \
        68 00 62 00 61 00 73 00 65 00 00 00 44 00 00 00 01 00 56 00 61 00 72 00 46 00 69 00 6c 00 65 00 49 00 6e 00 66 \
        00 6f 00 00 00 00 00 24 00 04 00 00 00 54 00 72 00 61 00 6e 00 73 00 6c 00 61 00 74 00 69 00 6f 00 6e 00 00 00 \
        00 00 09 04 b0 04";

    fn bytes(hex: &str) -> Vec<u8> {
        hex.split_whitespace().map(|byte| u8::from_str_radix(byte, 16).unwrap()).collect()
    }

    #[test]
    fn matches_llvm_rc() {
        let strings = [("CompanyName", "notchbase".to_owned()), ("FileDescription", "notchbase".to_owned())];
        assert_eq!(version_info([0, 36, 0, 0], &strings), bytes(LLVM_RC));
    }

    #[test]
    fn version_numbers_fill_both_halves() {
        let info = version_info([1, 2, 3, 4], &[]);
        let fixed = &info[40..92];
        let word = |at: usize| u32::from_le_bytes(fixed[at..at + 4].try_into().unwrap());
        assert_eq!(word(0), SIGNATURE);
        assert_eq!([word(8), word(12)], [0x0001_0002, 0x0003_0004], "file version");
        assert_eq!([word(16), word(20)], [0x0001_0002, 0x0003_0004], "product version");
    }

    #[test]
    fn length_covers_the_whole_block() {
        let info = version_info([0, 1, 0, 0], &[("ProductName", "notchbase".to_owned())]);
        assert_eq!(usize::from(u16::from_le_bytes([info[0], info[1]])), info.len());
    }

    #[test]
    fn text_values_count_characters_with_the_terminator() {
        let info = version_info([0, 1, 0, 0], &[("Comments", "é".to_owned())]);
        let key = "Comments".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
        let at = info.windows(key.len()).position(|window| window == key).unwrap() - 6;
        assert_eq!(u16::from_le_bytes([info[at + 2], info[at + 3]]), 2);
    }
}
