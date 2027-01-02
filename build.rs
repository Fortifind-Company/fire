//! Gives `fire.exe` its icon. Apps made by `fire build` are copies of it, so they have it too.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/fire.ico");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    let ico = std::fs::read("assets/fire.ico").expect("the icon is there");
    let to = format!("{}/icon.res", std::env::var("OUT_DIR").expect("cargo sets it"));
    std::fs::write(&to, resources(&ico)).expect("cargo's folder can be written");
    println!("cargo:rustc-link-arg-bins={to}");
}

/// A `.res` file, which the linker of Windows takes: a picture for each size, and a list of them.
fn resources(ico: &[u8]) -> Vec<u8> {
    const PICTURE: u16 = 3;
    const LIST: u16 = 14;
    let number = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().expect("4 bytes")) as usize;
    let count = u16::from_le_bytes([ico[4], ico[5]]);
    // Every such file starts with an empty one.
    let mut out = Vec::new();
    add(&mut out, 0, 0, &[]);
    let mut list = ico[..6].to_vec();
    for i in 0..count {
        let entry = 6 + i as usize * 16;
        let (size, start) = (number(entry + 8), number(entry + 12));
        add(&mut out, PICTURE, i + 1, &ico[start..start + size]);
        // The list says which picture it is, and not where it is in the file.
        list.extend(&ico[entry..entry + 12]);
        list.extend((i + 1).to_le_bytes());
    }
    add(&mut out, LIST, 1, &list);
    out
}

fn add(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    const HEAD: u32 = 32;
    const ENGLISH: u32 = 0x409 << 16;
    let language = if kind == 0 { 0 } else { ENGLISH };
    let numbers = [data.len() as u32, HEAD, 0xFFFF | (kind as u32) << 16, 0xFFFF | (id as u32) << 16, 0, language, 0, 0];
    out.extend(numbers.iter().flat_map(|n| n.to_le_bytes()));
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}
