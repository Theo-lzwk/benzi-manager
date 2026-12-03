//! 人工构造带本地头、中央目录与 EOCD 的 store 压缩包。
pub fn archive(entries: &[(&[u8], &[u8])], zip64: bool) -> Vec<u8> {
    let mut local = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let mut crc = u32::MAX;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = (crc >> 1) ^ ((0u32.wrapping_sub(crc & 1)) & 0xedb88320);
            }
        }
        let crc = !crc;
        let off = local.len() as u32;
        let mut header = vec![0u8; 30];
        header[..4].copy_from_slice(b"PK\x03\x04");
        header[4..6].copy_from_slice(&20u16.to_le_bytes());
        header[14..18].copy_from_slice(&crc.to_le_bytes());
        for start in [18, 22] {
            header[start..start + 4].copy_from_slice(&(data.len() as u32).to_le_bytes());
        }
        header[26..28].copy_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&header);
        local.extend_from_slice(name);
        local.extend_from_slice(data);
        let mut h = vec![0; 46];
        h[..4].copy_from_slice(b"PK\x01\x02");
        h[6..32].copy_from_slice(&header[4..30]);
        h[42..46].copy_from_slice(&off.to_le_bytes());
        if zip64 {
            h[20..28].fill(255);
            h[42..46].fill(255);
            h[30..32].copy_from_slice(&28u16.to_le_bytes());
        }
        central.extend(h);
        central.extend_from_slice(name);
        if zip64 {
            central.extend([1, 0, 24, 0]);
            central.extend((data.len() as u64).to_le_bytes());
            central.extend((data.len() as u64).to_le_bytes());
            central.extend(u64::from(off).to_le_bytes());
        }
    }
    let start = local.len() as u32;
    let size = central.len() as u32;
    local.extend(central);
    if zip64 {
        let pos = local.len() as u64;
        local.extend(b"PK\x06\x06");
        local.extend(44u64.to_le_bytes());
        local.extend([45, 0, 45, 0]);
        local.extend([0; 8]);
        local.extend((entries.len() as u64).to_le_bytes());
        local.extend((entries.len() as u64).to_le_bytes());
        local.extend(u64::from(size).to_le_bytes());
        local.extend(u64::from(start).to_le_bytes());
        local.extend(b"PK\x06\x07");
        local.extend([0; 4]);
        local.extend(pos.to_le_bytes());
        local.extend(1u32.to_le_bytes());
    }
    local.extend(b"PK\x05\x06");
    local.extend([0; 4]);
    let count = if zip64 {
        u16::MAX
    } else {
        entries.len() as u16
    };
    local.extend(count.to_le_bytes());
    local.extend(count.to_le_bytes());
    local.extend(if zip64 { u32::MAX } else { size }.to_le_bytes());
    local.extend(if zip64 { u32::MAX } else { start }.to_le_bytes());
    local.extend([0; 2]);
    local
}
