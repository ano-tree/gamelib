//! 纯 Rust 资源编译器：把 assets/gamelib.ico 作为 RT_ICON / RT_GROUP_ICON
//! 直接写进 COFF 对象，再由 GNU/MinGW 链接器嵌入 exe 的 .rsrc 段。
//! 不依赖 windres、llvm-rc、C++ 运行时，也不产生任何运行时外部文件依赖。

use std::env;
use std::path::PathBuf;

/// 图标位置：优先 crate 内 `assets/`，其次仓库根 `assets/`。
/// 用 CARGO_MANIFEST_DIR 拼相对路径，保证 clone 下来在任意目录都能编译。
fn ico_path() -> PathBuf {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let candidates = [
        manifest.join("assets").join("gamelib.ico"),
        manifest.join("..").join("assets").join("gamelib.ico"),
    ];
    if let Some(p) = candidates.iter().find(|p| p.is_file()) {
        return p.clone();
    }
    panic!(
        "找不到图标文件，已尝试：{}",
        candidates
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("、")
    );
}

fn main() {
    let ico_path = ico_path();
    println!("cargo:rerun-if-changed={}", ico_path.display());
    println!("cargo:rerun-if-changed=build.rs");

    let ico = std::fs::read(&ico_path)
        .unwrap_or_else(|e| panic!("无法读取图标 {}：{}", ico_path.display(), e));
    let (rsrc, relocs) = build_rsrc(&ico);
    let object = coff_object(&rsrc, &relocs);
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("gamelib_icon.res.o");
    std::fs::write(&out, object).expect("写入图标资源对象失败");
    // 使用正斜杠，避免 GNU ld 对反斜杠的转义歧义
    println!(
        "cargo:rustc-link-arg={}",
        out.to_string_lossy().replace('\\', "/")
    );
}

/// 资源段写入器。所有偏移都相对 .rsrc 段起始位置。
struct Writer {
    buf: Vec<u8>,
    /// 每个 IMAGE_RESOURCE_DATA_ENTRY.OffsetToData 字段在 .rsrc 内的偏移。
    /// 这些字段需要 COFF 重定位：链接器会把它改成最终 RVA。
    data_offset_fields: Vec<usize>,
}

impl Writer {
    fn new() -> Self {
        Self {
            buf: Vec::new(),
            data_offset_fields: Vec::new(),
        }
    }

    fn align4(&mut self) {
        while self.buf.len() % 4 != 0 {
            self.buf.push(0);
        }
    }

    fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// IMAGE_RESOURCE_DIRECTORY，跟随 8 字节/项的 ID 条目
    fn dir(&mut self, ids: &[u32]) -> usize {
        self.align4();
        let off = self.buf.len();
        self.u32(0); // Characteristics
        self.u32(0); // TimeDateStamp
        self.u16(0); // MajorVersion
        self.u16(0); // MinorVersion
        self.u16(0); // NumberOfNamedEntries
        self.u16(ids.len() as u16); // NumberOfIdEntries
        for &id in ids {
            self.u32(id);
            self.u32(0); // 稍后由 patch 填入
        }
        off
    }

    fn patch(&mut self, dir_off: usize, index: usize, target: usize, is_dir: bool) {
        let p = dir_off + 16 + index * 8 + 4;
        let value = (target as u32) | if is_dir { 0x8000_0000 } else { 0 };
        self.buf[p..p + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// IMAGE_RESOURCE_DATA_ENTRY
    fn data_entry(&mut self, data_off: usize, size: usize) -> usize {
        self.align4();
        let off = self.buf.len();
        self.data_offset_fields.push(off);
        self.u32(data_off as u32);
        self.u32(size as u32);
        self.u32(0); // CodePage
        self.u32(0); // Reserved
        off
    }

    fn data(&mut self, bytes: &[u8]) -> usize {
        self.align4();
        let off = self.buf.len();
        self.buf.extend_from_slice(bytes);
        self.align4();
        off
    }
}

/// 构造完整的 .rsrc 树：RT_ICON(3) 与 RT_GROUP_ICON(14)
fn build_rsrc(ico: &[u8]) -> (Vec<u8>, Vec<usize>) {
    assert!(ico.len() >= 6, "ICO 文件过短");
    assert_eq!(u16::from_le_bytes([ico[0], ico[1]]), 0, "ICO reserved 非法");
    assert_eq!(u16::from_le_bytes([ico[2], ico[3]]), 1, "ICO type 非法");
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    assert!(count > 0, "ICO 不含图像");

    let mut w = Writer::new();
    let root = w.dir(&[3, 14]);
    let icon_ids: Vec<u32> = (1..=count as u32).collect();
    let icon_l2 = w.dir(&icon_ids);
    w.patch(root, 0, icon_l2, true);
    let group_l2 = w.dir(&[1]);
    w.patch(root, 1, group_l2, true);

    // GRPICONDIR：6 字节头 + 每个图标 14 字节
    let mut group = Vec::with_capacity(6 + count * 14);
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(count as u16).to_le_bytes());

    for i in 0..count {
        let e = 6 + i * 16;
        assert!(e + 16 <= ico.len(), "ICO 目录项越界");
        let width = ico[e];
        let height = ico[e + 1];
        let colors = ico[e + 2];
        let planes = u16::from_le_bytes([ico[e + 4], ico[e + 5]]);
        let bpp = u16::from_le_bytes([ico[e + 6], ico[e + 7]]);
        let size = u32::from_le_bytes([ico[e + 8], ico[e + 9], ico[e + 10], ico[e + 11]]) as usize;
        let offset = u32::from_le_bytes([ico[e + 12], ico[e + 13], ico[e + 14], ico[e + 15]])
            as usize;
        assert!(offset + size <= ico.len(), "ICO 图像数据越界");

        group.push(width);
        group.push(height);
        group.push(colors);
        group.push(0);
        group.extend_from_slice(&planes.to_le_bytes());
        group.extend_from_slice(&bpp.to_le_bytes());
        group.extend_from_slice(&(size as u32).to_le_bytes());
        group.extend_from_slice(&((i + 1) as u16).to_le_bytes());

        let l3 = w.dir(&[0x0409]);
        w.patch(icon_l2, i, l3, true);
        let data = w.data(&ico[offset..offset + size]);
        let entry = w.data_entry(data, size);
        w.patch(l3, 0, entry, false);
    }

    let group_data = w.data(&group);
    let group_entry = w.data_entry(group_data, group.len());
    let group_l3 = w.dir(&[0x0409]);
    w.patch(group_l2, 0, group_l3, true);
    w.patch(group_l3, 0, group_entry, false);

    (w.buf, w.data_offset_fields)
}

/// 把资源数据包装成 AMD64 COFF 对象，链接器可直接接收。
///
/// 关键点：IMAGE_RESOURCE_DATA_ENTRY.OffsetToData 必须被链接器改写为最终 RVA。
/// 因此为每个字段生成 IMAGE_REL_AMD64_ADDR32NB 重定位，指向 .rsrc 节符号。
/// 这与 windres 生成的 .res 对象行为一致。
fn coff_object(rsrc: &[u8], relocs: &[usize]) -> Vec<u8> {
    const FILE_HEADER: usize = 20;
    const SECTION_HEADER: usize = 40;
    const RELOC_SIZE: usize = 10;
    const SYMBOL_SIZE: usize = 18;

    let raw_data_ptr = FILE_HEADER + SECTION_HEADER;
    let reloc_ptr = raw_data_ptr + rsrc.len();
    let reloc_bytes = relocs.len() * RELOC_SIZE;
    let symbol_ptr = (reloc_ptr + reloc_bytes + 3) & !3;

    let mut o = Vec::with_capacity(symbol_ptr + SYMBOL_SIZE + 4);
    // IMAGE_FILE_HEADER (20 bytes)
    o.extend_from_slice(&0x8664u16.to_le_bytes()); // Machine: AMD64
    o.extend_from_slice(&1u16.to_le_bytes()); // NumberOfSections
    o.extend_from_slice(&0u32.to_le_bytes()); // TimeDateStamp
    o.extend_from_slice(&(symbol_ptr as u32).to_le_bytes()); // PointerToSymbolTable
    o.extend_from_slice(&2u32.to_le_bytes()); // NumberOfSymbols（.rsrc 符号 + 辅助记录）
    o.extend_from_slice(&0u16.to_le_bytes()); // SizeOfOptionalHeader
    o.extend_from_slice(&0u16.to_le_bytes()); // Characteristics
    // IMAGE_SECTION_HEADER (40 bytes)
    o.extend_from_slice(b".rsrc\0\0\0");
    o.extend_from_slice(&0u32.to_le_bytes()); // VirtualSize
    o.extend_from_slice(&0u32.to_le_bytes()); // VirtualAddress
    o.extend_from_slice(&(rsrc.len() as u32).to_le_bytes()); // SizeOfRawData
    o.extend_from_slice(&(raw_data_ptr as u32).to_le_bytes()); // PointerToRawData
    o.extend_from_slice(&(reloc_ptr as u32).to_le_bytes()); // PointerToRelocations
    o.extend_from_slice(&0u32.to_le_bytes()); // PointerToLinenumbers
    o.extend_from_slice(&(relocs.len() as u16).to_le_bytes()); // NumberOfRelocations
    o.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    // CNT_INITIALIZED_DATA | ALIGN_4BYTES | MEM_READ
    o.extend_from_slice(&0x4010_0040u32.to_le_bytes());
    o.extend_from_slice(rsrc);

    // IMAGE_RELOCATION：把 OffsetToData 字段改为 .rsrc 节内偏移对应的 RVA
    for &field in relocs {
        o.extend_from_slice(&(field as u32).to_le_bytes()); // VirtualAddress
        o.extend_from_slice(&0u32.to_le_bytes()); // SymbolTableIndex = .rsrc 节符号
        o.extend_from_slice(&3u16.to_le_bytes()); // IMAGE_REL_AMD64_ADDR32NB
    }

    while o.len() < symbol_ptr {
        o.push(0);
    }
    // IMAGE_SYMBOL：8 字节短名，避免 BFD 把它当作字符串表长名
    o.extend_from_slice(b".rsrc\0\0\0");
    o.extend_from_slice(&0u32.to_le_bytes()); // Value = 节内偏移 0
    o.extend_from_slice(&1i16.to_le_bytes()); // SectionNumber = 1
    o.extend_from_slice(&0u16.to_le_bytes()); // Type
    o.push(3); // StorageClass = IMAGE_SYM_CLASS_STATIC
    o.push(1); // NumberOfAuxSymbols
    // 辅助节定义记录（IMAGE_AUX_SYMBOL）
    o.extend_from_slice(&(rsrc.len() as u32).to_le_bytes()); // Length
    o.extend_from_slice(&(relocs.len() as u16).to_le_bytes()); // NumberOfRelocations
    o.extend_from_slice(&0u16.to_le_bytes()); // NumberOfLinenumbers
    o.extend_from_slice(&0u32.to_le_bytes()); // CheckSum
    o.extend_from_slice(&1u16.to_le_bytes()); // Number
    o.push(0); // Selection
    o.push(0); // Reserved
    // COFF 字符串表（空）
    o.extend_from_slice(&4u32.to_le_bytes());
    o
}
