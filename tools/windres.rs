//! Minimal pure-Rust x86_64 PE/COFF `.rsrc` compiler for `embed-resource` / `tauri-winres`.
//! Supports `RT_ICON` (3), `RT_GROUP_ICON` (14), and `RT_MANIFEST` (24) with Common Controls v6.

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const DEFAULT_MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;

fn u16_le(buf: &mut Vec<u8>, v: u16) { buf.extend_from_slice(&v.to_le_bytes()); }
fn u32_le(buf: &mut Vec<u8>, v: u32) { buf.extend_from_slice(&v.to_le_bytes()); }

fn read_u16(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn read_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn align4(buf: &mut Vec<u8>) {
    while buf.len() % 4 != 0 {
        buf.push(0);
    }
}

fn parse_ico(ico_bytes: &[u8]) -> Option<(Vec<u8>, Vec<Vec<u8>>)> {
    if ico_bytes.len() < 6 { return None; }
    let count = read_u16(ico_bytes, 4) as usize;
    if count == 0 || ico_bytes.len() < 6 + count * 16 { return None; }
    let mut grp = Vec::with_capacity(6 + count * 14);
    u16_le(&mut grp, 0); // reserved
    u16_le(&mut grp, 1); // type = icon
    u16_le(&mut grp, count as u16);
    let mut images = Vec::with_capacity(count);
    for i in 0..count {
        let e = 6 + i * 16;
        let bytes_in_res = read_u32(ico_bytes, e + 8) as usize;
        let image_offset = read_u32(ico_bytes, e + 12) as usize;
        if image_offset + bytes_in_res > ico_bytes.len() { return None; }
        // GRPICONDIRENTRY is first 12 bytes of ICONDIRENTRY + 2-byte nID
        grp.extend_from_slice(&ico_bytes[e..e + 12]);
        u16_le(&mut grp, (i + 1) as u16);
        images.push(ico_bytes[image_offset..image_offset + bytes_in_res].to_vec());
    }
    Some((grp, images))
}

fn unescape_rc_path(raw: &str) -> String {
    raw.replace("\\\\", "\\")
}

fn push_utf16z(buf: &mut Vec<u8>, s: &str) {
    for u in s.encode_utf16() {
        u16_le(buf, u);
    }
    u16_le(buf, 0);
}

fn build_ver_block(key: &str, wtype: u16, value: &[u8], val_len_units: u16, children: &[Vec<u8>]) -> Vec<u8> {
    let mut b = Vec::new();
    u16_le(&mut b, 0); // wLength placeholder
    u16_le(&mut b, val_len_units);
    u16_le(&mut b, wtype);
    push_utf16z(&mut b, key);
    align4(&mut b);
    if !value.is_empty() {
        b.extend_from_slice(value);
        align4(&mut b);
    }
    for ch in children {
        align4(&mut b);
        b.extend_from_slice(ch);
    }
    let len = b.len() as u16;
    b[0..2].copy_from_slice(&len.to_le_bytes());
    b
}

fn parse_ver_quad(s: &str) -> Option<[u16; 4]> {
    let nums: Vec<u16> = s
        .split(',')
        .map(|p| p.trim().parse::<u16>().ok())
        .collect::<Option<Vec<_>>>()?;
    if nums.len() == 4 {
        Some([nums[0], nums[1], nums[2], nums[3]])
    } else {
        None
    }
}

fn build_rt_version(rc_text: &str) -> Option<Vec<u8>> {
    if !rc_text.contains("VERSIONINFO") {
        return None;
    }
    let mut file_ver = [2u16, 0, 0, 0];
    let mut prod_ver = [2u16, 0, 0, 0];
    let mut strings: Vec<(String, String)> = Vec::new();
    for line in rc_text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("FILEVERSION ") {
            if let Some(q) = parse_ver_quad(rest) { file_ver = q; }
        } else if let Some(rest) = t.strip_prefix("PRODUCTVERSION ") {
            if let Some(q) = parse_ver_quad(rest) { prod_ver = q; }
        } else if let Some(rest) = t.strip_prefix("VALUE ") {
            // e.g. VALUE "ProductName", "D2R 시세검색"
            if let Some((k_part, v_part)) = rest.split_once(',') {
                let k = k_part.trim().trim_matches('"');
                let v = v_part.trim().trim_matches('"');
                if !k.is_empty() && k != "Translation" && !v.is_empty() {
                    strings.push((k.to_string(), v.to_string()));
                }
            }
        }
    }
    if strings.is_empty() {
        return None;
    }

    // VS_FIXEDFILEINFO (52 bytes)
    let mut ffi = Vec::with_capacity(52);
    u32_le(&mut ffi, 0xFEEF_04BD); // dwSignature
    u32_le(&mut ffi, 0x0001_0000); // dwStrucVersion
    u32_le(&mut ffi, ((file_ver[0] as u32) << 16) | (file_ver[1] as u32));
    u32_le(&mut ffi, ((file_ver[2] as u32) << 16) | (file_ver[3] as u32));
    u32_le(&mut ffi, ((prod_ver[0] as u32) << 16) | (prod_ver[1] as u32));
    u32_le(&mut ffi, ((prod_ver[2] as u32) << 16) | (prod_ver[3] as u32));
    u32_le(&mut ffi, 0x0000_003F); // dwFileFlagsMask
    u32_le(&mut ffi, 0);           // dwFileFlags
    u32_le(&mut ffi, 0x0004_0004); // dwFileOS = VOS_NT_WINDOWS32
    u32_le(&mut ffi, 0x0000_0001); // dwFileType = VFT_APP
    u32_le(&mut ffi, 0);           // dwFileSubtype
    u32_le(&mut ffi, 0);           // dwFileDateMS
    u32_le(&mut ffi, 0);           // dwFileDateLS

    let str_blocks: Vec<Vec<u8>> = strings
        .iter()
        .map(|(k, v)| {
            let mut val = Vec::new();
            push_utf16z(&mut val, v);
            let words = (val.len() / 2) as u16;
            build_ver_block(k, 1, &val, words, &[])
        })
        .collect();
    let str_table = build_ver_block("040904b0", 1, &[], 0, &str_blocks);
    let str_file_info = build_ver_block("StringFileInfo", 1, &[], 0, &[str_table]);

    let mut trans_val = Vec::with_capacity(4);
    u16_le(&mut trans_val, 0x0409); // US English
    u16_le(&mut trans_val, 0x04B0); // Unicode (1200)
    let trans_block = build_ver_block("Translation", 0, &trans_val, 4, &[]);
    let var_file_info = build_ver_block("VarFileInfo", 1, &[], 0, &[trans_block]);

    Some(build_ver_block("VS_VERSION_INFO", 0, &ffi, ffi.len() as u16, &[str_file_info, var_file_info]))
}

/// Build an x86_64 COFF object file containing `.rsrc` for `(type_id -> (name_id -> (lang_id -> data)))`.
fn build_rsrc_coff(tree: &BTreeMap<u32, BTreeMap<u32, BTreeMap<u32, Vec<u8>>>>) -> Vec<u8> {
    // Pass 1: compute exact layout inside `.rsrc` section.
    // Level 1: Type directory (16 + 8 * num_types)
    // Level 2: One Name directory per Type
    // Level 3: One Lang directory per (Type, Name)
    // Leaf: One IMAGE_RESOURCE_DATA_ENTRY (16 bytes) per (Type, Name, Lang)
    // Data: 4-byte aligned raw resource payloads
    let num_types = tree.len();
    let mut pos = 16 + 8 * num_types;

    let mut type_dir_offs: Vec<(u32, usize)> = Vec::new();
    let mut name_dir_offs: Vec<(u32, u32, usize)> = Vec::new();
    let mut leaf_offs: Vec<(u32, u32, u32, usize)> = Vec::new();

    for (&ty, names) in tree {
        type_dir_offs.push((ty, pos));
        pos += 16 + 8 * names.len();
    }
    for (&ty, names) in tree {
        for (&nm, langs) in names {
            name_dir_offs.push((ty, nm, pos));
            pos += 16 + 8 * langs.len();
        }
    }
    for (&ty, names) in tree {
        for (&nm, langs) in names {
            for (&lang, _) in langs {
                leaf_offs.push((ty, nm, lang, pos));
                pos += 16;
            }
        }
    }
    while pos % 4 != 0 { pos += 1; }

    let mut data_offs: BTreeMap<(u32, u32, u32), (usize, usize)> = BTreeMap::new();
    for (&ty, names) in tree {
        for (&nm, langs) in names {
            for (&lang, bytes) in langs {
                while pos % 4 != 0 { pos += 1; }
                data_offs.insert((ty, nm, lang), (pos, bytes.len()));
                pos += bytes.len();
            }
        }
    }

    // Pass 2: emit `.rsrc` bytes and record ADDR32NB relocation offsets for every leaf's OffsetToData field.
    let mut rsrc = Vec::with_capacity(pos + 16);
    let mut reloc_offsets: Vec<u32> = Vec::new();

    // Level 1: Type directory
    u32_le(&mut rsrc, 0); u32_le(&mut rsrc, 0); u16_le(&mut rsrc, 0); u16_le(&mut rsrc, 0);
    u16_le(&mut rsrc, 0); u16_le(&mut rsrc, num_types as u16);
    for &(ty, off) in &type_dir_offs {
        u32_le(&mut rsrc, ty);
        u32_le(&mut rsrc, 0x8000_0000 | (off as u32));
    }

    // Level 2: Name directories
    for (&ty, names) in tree {
        u32_le(&mut rsrc, 0); u32_le(&mut rsrc, 0); u16_le(&mut rsrc, 0); u16_le(&mut rsrc, 0);
        u16_le(&mut rsrc, 0); u16_le(&mut rsrc, names.len() as u16);
        for (&nm, _) in names {
            let off = name_dir_offs.iter().find(|&&(t, n, _)| t == ty && n == nm).unwrap().2;
            u32_le(&mut rsrc, nm);
            u32_le(&mut rsrc, 0x8000_0000 | (off as u32));
        }
    }

    // Level 3: Lang directories
    for (&ty, names) in tree {
        for (&nm, langs) in names {
            u32_le(&mut rsrc, 0); u32_le(&mut rsrc, 0); u16_le(&mut rsrc, 0); u16_le(&mut rsrc, 0);
            u16_le(&mut rsrc, 0); u16_le(&mut rsrc, langs.len() as u16);
            for (&lang, _) in langs {
                let off = leaf_offs.iter().find(|&&(t, n, l, _)| t == ty && n == nm && l == lang).unwrap().3;
                u32_le(&mut rsrc, lang);
                u32_le(&mut rsrc, off as u32);
            }
        }
    }

    // Leaves: IMAGE_RESOURCE_DATA_ENTRY (OffsetToData gets IMAGE_REL_AMD64_ADDR32NB relocation against `.rsrc`)
    for (&ty, names) in tree {
        for (&nm, langs) in names {
            for (&lang, _) in langs {
                let (doff, dlen) = data_offs[&(ty, nm, lang)];
                reloc_offsets.push(rsrc.len() as u32);
                u32_le(&mut rsrc, doff as u32);
                u32_le(&mut rsrc, dlen as u32);
                u32_le(&mut rsrc, 65001); // UTF-8 codepage
                u32_le(&mut rsrc, 0);
            }
        }
    }
    align4(&mut rsrc);

    // Payloads
    for (&ty, names) in tree {
        for (&nm, langs) in names {
            for (&lang, bytes) in langs {
                align4(&mut rsrc);
                debug_assert_eq!(rsrc.len(), data_offs[&(ty, nm, lang)].0);
                rsrc.extend_from_slice(bytes);
            }
        }
    }
    align4(&mut rsrc);

    // Assemble x86_64 COFF object:
    // COFF Header (20 bytes) + 1 Section Header (40 bytes) = 60 bytes
    let raw_data_ptr: u32 = 60;
    let reloc_ptr: u32 = raw_data_ptr + rsrc.len() as u32;
    let symtab_ptr: u32 = reloc_ptr + (reloc_offsets.len() as u32) * 10;

    let mut obj = Vec::with_capacity(symtab_ptr as usize + 64);
    // IMAGE_FILE_HEADER
    u16_le(&mut obj, 0x8664); // Machine = IMAGE_FILE_MACHINE_AMD64
    u16_le(&mut obj, 1);      // NumberOfSections = 1
    u32_le(&mut obj, 0);      // TimeDateStamp
    u32_le(&mut obj, symtab_ptr);
    u32_le(&mut obj, 1);      // NumberOfSymbols = 1 (`.rsrc` section symbol)
    u16_le(&mut obj, 0);      // SizeOfOptionalHeader
    u16_le(&mut obj, 0);      // Characteristics

    // IMAGE_SECTION_HEADER (`.rsrc`)
    obj.extend_from_slice(b".rsrc\0\0\0");
    u32_le(&mut obj, 0); // VirtualSize
    u32_le(&mut obj, 0); // VirtualAddress
    u32_le(&mut obj, rsrc.len() as u32); // SizeOfRawData
    u32_le(&mut obj, raw_data_ptr);      // PointerToRawData
    u32_le(&mut obj, reloc_ptr);         // PointerToRelocations
    u32_le(&mut obj, 0);                 // PointerToLinenumbers
    u16_le(&mut obj, reloc_offsets.len() as u16); // NumberOfRelocations
    u16_le(&mut obj, 0);                 // NumberOfLinenumbers
    u32_le(&mut obj, 0x4000_0040);       // IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_MEM_READ

    // Section raw bytes
    obj.extend_from_slice(&rsrc);

    // Relocations (IMAGE_REL_AMD64_ADDR32NB = 3, SymbolTableIndex = 0)
    for off in reloc_offsets {
        u32_le(&mut obj, off);
        u32_le(&mut obj, 0);
        u16_le(&mut obj, 3);
    }

    // Symbol table: 1 symbol (`.rsrc`, SectionNumber = 1, StorageClass = IMAGE_SYM_CLASS_STATIC = 3)
    obj.extend_from_slice(b".rsrc\0\0\0");
    u32_le(&mut obj, 0); // Value
    u16_le(&mut obj, 1); // SectionNumber (1-based)
    u16_le(&mut obj, 0); // Type
    obj.push(3);         // StorageClass = STATIC
    obj.push(0);         // NumberOfAuxSymbols

    // String table size (4 bytes, empty)
    u32_le(&mut obj, 4);
    obj
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() <= 1 {
        return; // Support `embed-resource`'s `is_runnable("windres")` probe cleanly
    }
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--input" | "-i" if i + 1 < args.len() => { input = Some(PathBuf::from(&args[i + 1])); i += 2; }
            "--output" | "-o" if i + 1 < args.len() => { output = Some(PathBuf::from(&args[i + 1])); i += 2; }
            _ => { i += 1; }
        }
    }
    let Some(out_path) = output else {
        return;
    };

    let rc_text = input
        .as_ref()
        .and_then(|p| fs::read_to_string(p).ok())
        .unwrap_or_default();
    let rc_dir = input.as_ref().and_then(|p| p.parent()).unwrap_or_else(|| Path::new("."));

    let mut tree: BTreeMap<u32, BTreeMap<u32, BTreeMap<u32, Vec<u8>>>> = BTreeMap::new();
    let mut manifest_bytes: Option<Vec<u8>> = None;

    // Parse ICON and MANIFEST entries from tauri-winres's generated `resource.rc`
    for line in rc_text.lines() {
        let t = line.trim();
        // e.g. `32512 ICON "C:\\...\\icon.ico"`
        if let Some((left, right)) = t.split_once(" ICON ") {
            if let Ok(icon_id) = left.trim().parse::<u32>() {
                let p_raw = right.trim().trim_matches('"');
                let p = PathBuf::from(unescape_rc_path(p_raw));
                let full = if p.is_absolute() { p } else { rc_dir.join(p) };
                if let Ok(ico_bytes) = fs::read(&full) {
                    if let Some((grp, imgs)) = parse_ico(&ico_bytes) {
                        for (idx, img) in imgs.into_iter().enumerate() {
                            tree.entry(3).or_default().entry((idx + 1) as u32).or_default().insert(0x0409, img);
                        }
                        tree.entry(14).or_default().entry(icon_id).or_default().insert(0x0409, grp);
                    }
                }
            }
        } else if t.starts_with("1 24 ") {
            let rest = t[5..].trim();
            if rest.starts_with('"') && rest.ends_with('"') && !rest.contains("<assembly") {
                let p = PathBuf::from(unescape_rc_path(rest.trim_matches('"')));
                let full = if p.is_absolute() { p } else { rc_dir.join(p) };
                if let Ok(mb) = fs::read(&full) {
                    manifest_bytes = Some(mb);
                }
            }
        }
    }

    // Handle inline `1 24 { "..." }` block generated by tauri-winres
    if manifest_bytes.is_none() {
        if let Some(pos) = rc_text.find("1 24") {
            let after = &rc_text[pos..];
            if let (Some(b1), Some(b2)) = (after.find('{'), after.find('}')) {
                let block = &after[b1 + 1..b2];
                let mut xml = String::new();
                for line in block.lines() {
                    let s = line.trim().trim_end_matches(',');
                    if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
                        let inner = &s[1..s.len() - 1];
                        xml.push_str(&inner.replace("\"\"", "\"").replace("\\\"", "\"").replace("\\n", "\n"));
                    }
                }
                if xml.contains("<assembly") {
                    manifest_bytes = Some(xml.into_bytes());
                }
            }
        }
    }

    let manifest = manifest_bytes.unwrap_or_else(|| DEFAULT_MANIFEST.as_bytes().to_vec());
    tree.entry(24).or_default().entry(1).or_default().insert(0x0409, manifest);

    if let Some(ver_bytes) = build_rt_version(&rc_text) {
        tree.entry(16).or_default().entry(1).or_default().insert(0x0409, ver_bytes);
    }

    let coff = build_rsrc_coff(&tree);
    if let Some(parent) = out_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(&out_path, &coff).expect("failed to write COFF resource object");
}
