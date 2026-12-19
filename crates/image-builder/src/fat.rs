//! Deterministic blank FAT16 data image for persistent `/home`.
//!
//! The image is an MBR-partitioned disk. Partition 1 starts at LBA 2048
//! (1 MiB alignment), uses type `0x0E` (FAT16 LBA), and holds a valid FAT16
//! filesystem with two identical FAT copies and an empty root directory. The
//! default size is 64 MiB; other sizes from 8 to 1024 MiB are supported.
//! Linux mounts the partition through the `vfat` driver with long-file-name
//! support, so the RustyOS desktop can keep files and `settings.toml` across
//! reboots when QEMU attaches the image as a virtio-blk disk.
//!
//! The generator also provides `verify_data_image`, a read-only structural
//! check for the MBR, BPB, FAT copies, and FAT table entries.

/// Default size of the persistent data image (64 MiB).
pub const DATA_IMAGE_BYTES: usize = 64 * 1024 * 1024;
/// Smallest configurable data image size.
pub const MIN_DATA_MIB: u32 = 8;
/// Largest configurable data image size.
pub const MAX_DATA_MIB: u32 = 1024;
/// First sector of partition 1 (1 MiB alignment).
pub const PARTITION_START_LBA: u32 = 2048;

const SECTOR_BYTES: usize = 512;
const RESERVED_SECTORS: u32 = 1;
const NUM_FATS: u32 = 2;
const ROOT_ENTRIES: u32 = 512;
const ROOT_DIR_SECTORS: u32 = (ROOT_ENTRIES * 32).div_ceil(SECTOR_BYTES as u32);
const MEDIA_DESCRIPTOR: u8 = 0xF8;
const VOLUME_ID: u32 = 0x5255_5354; // "RUST"
const VOLUME_LABEL: &[u8; 11] = b"RUSTYOSDATA";
const PARTITION_TYPE_FAT16_LBA: u8 = 0x0E;
/// MBR partition type for the ext4 install target (Linux filesystem).
pub const PARTITION_TYPE_LINUX: u8 = 0x83;
const MBR_DISK_SIGNATURE: u32 = 0x5255_5354; // "RUST"

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FatGeometry {
    total_sectors: u32,
    sectors_per_cluster: u8,
    fat_sectors: u32,
    clusters: u32,
}

/// Parsed information from a verified data image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DataImageInfo {
    pub total_bytes: usize,
    pub partition_start_lba: u32,
    pub partition_sectors: u32,
    pub sectors_per_cluster: u8,
    pub fat_sectors: u32,
    pub clusters: u32,
}

fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn get_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn get_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn initial_sectors_per_cluster(total_sectors: u32) -> Option<u32> {
    Some(match total_sectors {
        0..=0x8000 => 1,
        0x8001..=0x10000 => 2,
        0x10001..=0x20000 => 4,
        0x20001..=0x40000 => 8,
        0x40001..=0x80000 => 16,
        0x80001..=0x100000 => 32,
        0x100001..=0x200000 => 64,
        _ => return None,
    })
}

fn geometry_for_spc(total_sectors: u32, spc: u32) -> Option<(u32, u32)> {
    let mut fat_sectors = 1u32;
    loop {
        let reserved = RESERVED_SECTORS
            .checked_add(NUM_FATS.checked_mul(fat_sectors)?)?
            .checked_add(ROOT_DIR_SECTORS)?;
        if reserved >= total_sectors {
            return None;
        }
        let data_sectors = total_sectors - reserved;
        let clusters = data_sectors / spc;
        let needed_bytes = (u64::from(clusters) + 2) * 2;
        let needed = u32::try_from(needed_bytes.div_ceil(SECTOR_BYTES as u64)).ok()?;
        if needed <= fat_sectors {
            return Some((fat_sectors, clusters));
        }
        if needed > u32::from(u16::MAX) {
            return None;
        }
        fat_sectors = needed;
    }
}

fn geometry(total_bytes: usize) -> Result<FatGeometry, String> {
    if total_bytes == 0 || !total_bytes.is_multiple_of(SECTOR_BYTES) {
        return Err("data image size must be a non-zero multiple of 512 bytes".to_string());
    }
    let total_sectors = u32::try_from(total_bytes / SECTOR_BYTES)
        .map_err(|_| "data image is too large".to_string())?;
    let mut spc = initial_sectors_per_cluster(total_sectors)
        .ok_or_else(|| format!("incompatible FAT16 volume size {total_bytes} bytes"))?;
    loop {
        if spc > 64 {
            return Err(format!(
                "incompatible FAT16 volume size {total_bytes} bytes (too many clusters)"
            ));
        }
        let Some((fat_sectors, clusters)) = geometry_for_spc(total_sectors, spc) else {
            return Err(format!(
                "data image is too small for a FAT16 filesystem ({total_bytes} bytes)"
            ));
        };
        if clusters > 65524 {
            spc *= 2;
            continue;
        }
        if clusters < 4085 {
            return Err(format!(
                "data image is too small for a FAT16 filesystem ({total_bytes} bytes)"
            ));
        }
        return Ok(FatGeometry {
            total_sectors,
            sectors_per_cluster: u8::try_from(spc)
                .map_err(|_| "invalid cluster size".to_string())?,
            fat_sectors,
            clusters,
        });
    }
}

/// Build a FAT16 filesystem volume (without an MBR) of `total_bytes`.
///
/// `hidden_sectors` is stored in the BPB field at offset 28. It is 0 for a
/// superfloppy and equals the partition start LBA for an MBR partition.
pub fn build_fat16_volume_with_hidden(
    total_bytes: usize,
    hidden_sectors: u32,
) -> Result<Vec<u8>, String> {
    let geo = geometry(total_bytes)?;
    let mut image = vec![0u8; total_bytes];

    // Boot sector / BPB.
    image[0..3].copy_from_slice(&[0xEB, 0x3C, 0x90]);
    image[3..11].copy_from_slice(b"RUSTYOS ");
    put_u16(&mut image, 11, SECTOR_BYTES as u16);
    image[13] = geo.sectors_per_cluster;
    put_u16(&mut image, 14, RESERVED_SECTORS as u16);
    image[16] = NUM_FATS as u8;
    put_u16(&mut image, 17, ROOT_ENTRIES as u16);
    if geo.total_sectors <= u32::from(u16::MAX) {
        put_u16(&mut image, 19, geo.total_sectors as u16);
        put_u32(&mut image, 32, 0);
    } else {
        put_u16(&mut image, 19, 0);
        put_u32(&mut image, 32, geo.total_sectors);
    }
    image[21] = MEDIA_DESCRIPTOR;
    put_u16(&mut image, 22, geo.fat_sectors as u16);
    put_u16(&mut image, 24, 63); // sectors per track
    put_u16(&mut image, 26, 255); // heads
    put_u32(&mut image, 28, hidden_sectors);
    image[36] = 0x80; // drive number
    image[38] = 0x29; // extended boot signature
    put_u32(&mut image, 39, VOLUME_ID);
    image[43..54].copy_from_slice(VOLUME_LABEL);
    image[54..62].copy_from_slice(b"FAT16   ");
    image[510] = 0x55;
    image[511] = 0xAA;

    // FAT16 reserved entries: media descriptor plus end-of-chain marker.
    let fat_offset = RESERVED_SECTORS as usize * SECTOR_BYTES;
    let fat_len = geo.fat_sectors as usize * SECTOR_BYTES;
    for copy in 0..NUM_FATS as usize {
        let base = fat_offset + copy * fat_len;
        put_u16(&mut image, base, 0xFF00 | MEDIA_DESCRIPTOR as u16);
        put_u16(&mut image, base + 2, 0xFFFF);
    }

    // Root directory and data area stay all zero (unused clusters).
    Ok(image)
}

/// Build an MBR-partitioned FAT16 data image of `total_bytes`.
///
/// The MBR contains one partition entry covering sectors
/// `PARTITION_START_LBA..total_sectors`; the FAT16 filesystem starts there.
pub fn build_data_image(total_bytes: usize) -> Result<Vec<u8>, String> {
    if total_bytes == 0 || !total_bytes.is_multiple_of(SECTOR_BYTES) {
        return Err("data image size must be a non-zero multiple of 512 bytes".to_string());
    }
    let total_sectors = u32::try_from(total_bytes / SECTOR_BYTES)
        .map_err(|_| "data image is too large".to_string())?;
    if total_sectors <= PARTITION_START_LBA {
        return Err("data image is too small for an MBR partition".to_string());
    }
    let partition_sectors = total_sectors - PARTITION_START_LBA;
    let partition_bytes = partition_sectors as usize * SECTOR_BYTES;
    let volume = build_fat16_volume_with_hidden(partition_bytes, PARTITION_START_LBA)?;
    let mut image = vec![0u8; total_bytes];

    // Protective MBR with one FAT16 LBA partition entry.
    put_u32(&mut image, 440, MBR_DISK_SIGNATURE);
    image[446] = 0x00; // inactive
    image[447..450].copy_from_slice(&[0xFE, 0xFF, 0xFF]); // LBA-only start CHS
    image[450] = PARTITION_TYPE_FAT16_LBA;
    image[451..454].copy_from_slice(&[0xFE, 0xFF, 0xFF]); // LBA-only end CHS
    put_u32(&mut image, 454, PARTITION_START_LBA);
    put_u32(&mut image, 458, partition_sectors);
    image[510] = 0x55;
    image[511] = 0xAA;

    let partition_offset = PARTITION_START_LBA as usize * SECTOR_BYTES;
    image[partition_offset..partition_offset + volume.len()].copy_from_slice(&volume);
    Ok(image)
}

/// Build a blank MBR-partitioned ext4 install target of `total_bytes`.
///
/// The MBR has one Linux partition (type `0x83`) starting at LBA 2048. The
/// partition has no filesystem yet; booting with `rustyos.install=1` formats
/// it with ext4 and creates `/home/rusty`. The output is deterministic.
pub fn build_ext4_target_image(total_bytes: usize) -> Result<Vec<u8>, String> {
    if total_bytes == 0 || !total_bytes.is_multiple_of(SECTOR_BYTES) {
        return Err("data image size must be a non-zero multiple of 512 bytes".to_string());
    }
    let total_sectors = u32::try_from(total_bytes / SECTOR_BYTES)
        .map_err(|_| "data image is too large".to_string())?;
    if total_sectors <= PARTITION_START_LBA {
        return Err("data image is too small for an MBR partition".to_string());
    }
    let partition_sectors = total_sectors - PARTITION_START_LBA;
    let mut image = vec![0u8; total_bytes];
    put_u32(&mut image, 440, MBR_DISK_SIGNATURE);
    image[446] = 0x00; // inactive
    image[447..450].copy_from_slice(&[0xFE, 0xFF, 0xFF]);
    image[450] = PARTITION_TYPE_LINUX;
    image[451..454].copy_from_slice(&[0xFE, 0xFF, 0xFF]);
    put_u32(&mut image, 454, PARTITION_START_LBA);
    put_u32(&mut image, 458, partition_sectors);
    image[510] = 0x55;
    image[511] = 0xAA;
    Ok(image)
}

/// Convert a configured size in MiB to bytes, validating the range.
pub fn data_image_size_mib(mib: u32) -> Result<usize, String> {
    if !(MIN_DATA_MIB..=MAX_DATA_MIB).contains(&mib) {
        return Err(format!(
            "data image size must be between {MIN_DATA_MIB} and {MAX_DATA_MIB} MiB (got {mib} MiB)"
        ));
    }
    usize::try_from(mib)
        .ok()
        .and_then(|value| value.checked_mul(1024 * 1024))
        .ok_or_else(|| "data image size overflow".to_string())
}

/// Build the default 64 MiB partitioned data image.
pub fn build_default_data_image() -> Result<Vec<u8>, String> {
    build_data_image(DATA_IMAGE_BYTES)
}

/// Read-only structural check of an MBR-partitioned FAT16 data image.
///
/// Verifies the MBR signature and single FAT16 LBA partition, the FAT16 BPB
/// geometry and hidden-sector field, both FAT copies (identical, valid
/// reserved entries, and every FAT entry in range), and that the partition
/// fits inside the image.
pub fn verify_data_image(image: &[u8]) -> Result<DataImageInfo, String> {
    if image.len() < SECTOR_BYTES || !image.len().is_multiple_of(SECTOR_BYTES) {
        return Err("data image size is not a non-zero multiple of 512 bytes".to_string());
    }
    if image[510..512] != [0x55, 0xAA] {
        return Err("MBR is missing the 0x55AA boot signature".to_string());
    }
    let total_sectors = u32::try_from(image.len() / SECTOR_BYTES)
        .map_err(|_| "data image is too large".to_string())?;
    let mut used_partitions = 0usize;
    let mut chosen = None;
    for index in 0..4 {
        let offset = 446 + index * 16;
        let entry = &image[offset..offset + 16];
        let partition_type = entry[4];
        let sectors = get_u32(entry, 12);
        if partition_type == 0 && sectors == 0 {
            continue;
        }
        used_partitions += 1;
        if partition_type != PARTITION_TYPE_FAT16_LBA {
            return Err(format!(
                "partition {} has type 0x{partition_type:02x}, expected 0x{PARTITION_TYPE_FAT16_LBA:02x}",
                index + 1
            ));
        }
        let start = get_u32(entry, 8);
        if chosen.is_none() {
            chosen = Some((start, sectors));
        }
    }
    if used_partitions != 1 {
        return Err(format!(
            "expected exactly one MBR partition, found {used_partitions}"
        ));
    }
    let (start, sectors) = chosen.ok_or_else(|| "MBR has no partition entry".to_string())?;
    if start == 0 || sectors == 0 {
        return Err("MBR partition has zero start or sector count".to_string());
    }
    let end = start
        .checked_add(sectors)
        .ok_or_else(|| "MBR partition range overflows".to_string())?;
    if end > total_sectors {
        return Err(format!(
            "MBR partition end LBA {end} is past the image ({total_sectors} sectors)"
        ));
    }
    let part_offset = start as usize * SECTOR_BYTES;
    let part_len = sectors as usize * SECTOR_BYTES;
    let part = &image[part_offset..part_offset + part_len];
    if part.len() < SECTOR_BYTES || part[510..512] != [0x55, 0xAA] {
        return Err("FAT16 boot sector is missing the 0x55AA signature".to_string());
    }
    if get_u16(part, 11) as usize != SECTOR_BYTES {
        return Err("FAT16 BPB bytes-per-sector is not 512".to_string());
    }
    let spc = part[13];
    if !matches!(spc, 1 | 2 | 4 | 8 | 16 | 32 | 64) {
        return Err(format!("invalid FAT16 sectors-per-cluster value {spc}"));
    }
    if get_u16(part, 14) != RESERVED_SECTORS as u16 {
        return Err("FAT16 reserved sector count is not 1".to_string());
    }
    if part[16] as u32 != NUM_FATS {
        return Err("FAT16 BPB does not have two FAT copies".to_string());
    }
    let root_entries = get_u16(part, 17) as u32;
    if root_entries == 0 {
        return Err("FAT16 root directory has zero entries".to_string());
    }
    let total16 = get_u16(part, 19) as u32;
    let total32 = get_u32(part, 32);
    let bp_total = if total16 != 0 { total16 } else { total32 };
    if bp_total != sectors {
        return Err(format!(
            "FAT16 BPB sector count {bp_total} does not match partition size {sectors}"
        ));
    }
    if part[21] != MEDIA_DESCRIPTOR {
        return Err("FAT16 BPB media descriptor is not 0xF8".to_string());
    }
    let fat_sectors = get_u16(part, 22) as u32;
    if fat_sectors == 0 {
        return Err("FAT16 BPB has zero FAT sectors".to_string());
    }
    if get_u32(part, 28) != start {
        return Err(format!(
            "FAT16 hidden-sector field {} does not match partition start LBA {start}",
            get_u32(part, 28)
        ));
    }
    let root_dir_sectors = (root_entries * 32).div_ceil(SECTOR_BYTES as u32);
    let reserved_total = RESERVED_SECTORS
        .checked_add(NUM_FATS * fat_sectors)
        .and_then(|value| value.checked_add(root_dir_sectors))
        .ok_or_else(|| "FAT16 geometry overflow".to_string())?;
    if reserved_total >= sectors {
        return Err("FAT16 geometry leaves no data area".to_string());
    }
    let data_sectors = sectors - reserved_total;
    let clusters = data_sectors / u32::from(spc);
    if !(4085..=65524).contains(&clusters) {
        return Err(format!(
            "FAT16 cluster count {clusters} is outside 4085..=65524"
        ));
    }
    let needed_fat_bytes = (u64::from(clusters) + 2) * 2;
    let needed_fat_sectors = needed_fat_bytes.div_ceil(SECTOR_BYTES as u64);
    if u64::from(fat_sectors) < needed_fat_sectors {
        return Err("FAT16 tables are too small for the cluster count".to_string());
    }
    let fat_offset = RESERVED_SECTORS as usize * SECTOR_BYTES;
    let fat_len = fat_sectors as usize * SECTOR_BYTES;
    let first_fat = &part[fat_offset..fat_offset + fat_len];
    let second_offset = fat_offset + fat_len;
    let second_fat = &part[second_offset..second_offset + fat_len];
    if first_fat != second_fat {
        return Err("the two FAT16 tables differ".to_string());
    }
    if get_u16(first_fat, 0) != 0xFF00 | MEDIA_DESCRIPTOR as u16 || get_u16(first_fat, 2) != 0xFFFF
    {
        return Err("FAT16 reserved entries are invalid".to_string());
    }
    let last_cluster = clusters + 1;
    for index in 2..=last_cluster {
        let offset = index as usize * 2;
        if offset + 2 > first_fat.len() {
            return Err(format!("FAT16 entry {index} is outside the FAT"));
        }
        let value = get_u16(first_fat, offset);
        let valid = value == 0
            || value == 0xFFF7
            || (value >= 2 && u32::from(value) <= last_cluster)
            || value >= 0xFFF8;
        if !valid {
            return Err(format!(
                "FAT16 entry {index} has out-of-range value 0x{value:04x}"
            ));
        }
    }
    Ok(DataImageInfo {
        total_bytes: image.len(),
        partition_start_lba: start,
        partition_sectors: sectors,
        sectors_per_cluster: spc,
        fat_sectors,
        clusters,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16_at(bytes: &[u8], offset: usize) -> u16 {
        get_u16(bytes, offset)
    }

    fn u32_at(bytes: &[u8], offset: usize) -> u32 {
        get_u32(bytes, offset)
    }

    fn partition_offset() -> usize {
        PARTITION_START_LBA as usize * SECTOR_BYTES
    }

    #[test]
    fn default_image_is_64_mib_partitioned_and_deterministic() {
        let first = build_default_data_image().expect("data image");
        let second = build_default_data_image().expect("data image");
        assert_eq!(first.len(), DATA_IMAGE_BYTES);
        assert_eq!(first, second);
        let info = verify_data_image(&first).expect("verify default image");
        assert_eq!(info.partition_start_lba, PARTITION_START_LBA);
        assert_eq!(info.partition_sectors, 129_024);
        assert_eq!(info.total_bytes, DATA_IMAGE_BYTES);
        assert!(info.clusters >= 4085 && info.clusters <= 65524);
    }

    #[test]
    fn mbr_has_one_fat16_lba_partition_and_signature() {
        let image = build_default_data_image().expect("data image");
        assert_eq!(u32_at(&image, 440), MBR_DISK_SIGNATURE);
        assert_eq!(&image[510..512], &[0x55, 0xAA]);
        let entry = &image[446..462];
        assert_eq!(entry[4], PARTITION_TYPE_FAT16_LBA);
        let start = u32_at(entry, 8);
        let sectors = u32_at(entry, 12);
        assert_eq!(start, PARTITION_START_LBA);
        assert_eq!(sectors, 131_072 - PARTITION_START_LBA);
        for index in 1..4 {
            let offset = 446 + index * 16;
            assert!(image[offset..offset + 16].iter().all(|byte| *byte == 0));
        }
    }

    #[test]
    fn boot_sector_has_valid_fat16_geometry_and_hidden_sectors() {
        let image = build_default_data_image().expect("data image");
        let part = &image[partition_offset()..];
        assert_eq!(&part[0..3], &[0xEB, 0x3C, 0x90]);
        assert_eq!(u16_at(part, 11), 512);
        assert_eq!(part[13], 4);
        assert_eq!(u16_at(part, 14), 1);
        assert_eq!(part[16], 2);
        assert_eq!(u16_at(part, 17), 512);
        assert_eq!(u16_at(part, 19), 0);
        assert_eq!(u32_at(part, 28), PARTITION_START_LBA);
        assert_eq!(part[21], 0xF8);
        let fat_sectors = u32::from(u16_at(part, 22));
        assert_eq!(u32_at(part, 32), 129_024);
        assert_eq!(&part[43..54], VOLUME_LABEL);
        assert_eq!(&part[54..62], b"FAT16   ");
        assert_eq!(&part[510..512], &[0x55, 0xAA]);

        let geo = geometry(129_024 * SECTOR_BYTES).expect("geometry");
        assert_eq!(fat_sectors, geo.fat_sectors);
        assert!((4085..=65524).contains(&geo.clusters));
    }

    #[test]
    fn both_fat_copies_start_with_reserved_entries() {
        let image = build_default_data_image().expect("data image");
        let part = &image[partition_offset()..];
        let fat_sectors = u32::from(u16_at(part, 22)) as usize;
        let fat_bytes = fat_sectors * SECTOR_BYTES;
        let fat_offset = SECTOR_BYTES;
        assert_eq!(u16_at(part, fat_offset), 0xFFF8);
        assert_eq!(u16_at(part, fat_offset + 2), 0xFFFF);
        let second = fat_offset + fat_bytes;
        assert_eq!(u16_at(part, second), 0xFFF8);
        assert_eq!(u16_at(part, second + 2), 0xFFFF);
        assert_eq!(
            &part[fat_offset..fat_offset + fat_bytes],
            &part[second..second + fat_bytes]
        );
        let root_offset = fat_offset + 2 * fat_bytes;
        let root_bytes = ROOT_DIR_SECTORS as usize * SECTOR_BYTES;
        assert!(part[root_offset..root_offset + root_bytes]
            .iter()
            .all(|byte| *byte == 0));
    }

    #[test]
    fn configurable_sizes_validate_and_build() {
        for mib in [8u32, 16, 32, 64, 128, 256, 512, 1024] {
            let bytes = data_image_size_mib(mib).expect("size");
            assert_eq!(bytes, mib as usize * 1024 * 1024);
            let partition_bytes = bytes - partition_offset();
            let geo = geometry(partition_bytes).expect("geometry");
            assert_eq!(
                geo.total_sectors as usize * SECTOR_BYTES,
                partition_bytes,
                "partition sectors for {mib} MiB"
            );
            assert_eq!(
                u64::from(geo.total_sectors),
                u64::from(mib) * 2048 - u64::from(PARTITION_START_LBA)
            );
            assert!(
                (4085..=65524).contains(&geo.clusters),
                "FAT16 cluster count for {mib} MiB: {}",
                geo.clusters
            );
            assert!(geo.fat_sectors > 0);
            assert!((1..=64).contains(&geo.sectors_per_cluster));
            if mib <= 128 {
                let image = build_data_image(bytes).expect("image");
                let info = verify_data_image(&image).expect("verify");
                assert_eq!(info.total_bytes, bytes);
                assert_eq!(info.partition_start_lba, PARTITION_START_LBA);
                assert_eq!(info.sectors_per_cluster, geo.sectors_per_cluster);
                assert_eq!(info.fat_sectors, geo.fat_sectors);
                assert_eq!(info.clusters, geo.clusters);
            }
        }
        assert!(data_image_size_mib(0).is_err());
        assert!(data_image_size_mib(MIN_DATA_MIB - 1).is_err());
        assert!(data_image_size_mib(MAX_DATA_MIB + 1).is_err());
        assert!(build_data_image(0).is_err());
        assert!(build_data_image(1000).is_err());
        assert!(build_data_image(1024 * 1024).is_err());
    }

    #[test]
    fn ext4_target_is_blank_mbr_with_linux_partition() {
        let bytes = data_image_size_mib(64).expect("size");
        let image = build_ext4_target_image(bytes).expect("target");
        assert_eq!(image.len(), bytes);
        assert_eq!(&image[510..512], &[0x55, 0xAA]);
        let entry = &image[446..462];
        assert_eq!(entry[4], PARTITION_TYPE_LINUX);
        assert_eq!(u32_at(entry, 8), PARTITION_START_LBA);
        assert_eq!(u32_at(entry, 12), 131_072 - PARTITION_START_LBA);
        assert!(image[PARTITION_START_LBA as usize * SECTOR_BYTES..]
            .iter()
            .all(|byte| *byte == 0));
        assert!(build_ext4_target_image(0).is_err());
        assert!(build_ext4_target_image(1024).is_err());
        assert!(
            verify_data_image(&image).is_err(),
            "ext4 target is not FAT16"
        );
    }

    #[test]
    fn verify_rejects_broken_images() {
        let image = build_default_data_image().expect("data image");
        let mut bad_mbr = image.clone();
        bad_mbr[510] = 0;
        assert!(verify_data_image(&bad_mbr).is_err());

        let mut bad_fat = image.clone();
        let part = partition_offset();
        let fat_sectors = u32::from(u16_at(&bad_fat[part..], 22)) as usize;
        bad_fat[part + SECTOR_BYTES + fat_sectors * SECTOR_BYTES + 4] ^= 0x01;
        assert!(verify_data_image(&bad_fat).is_err());

        let mut bad_hidden = image.clone();
        put_u32(&mut bad_hidden, part + 28, 0);
        assert!(verify_data_image(&bad_hidden).is_err());

        let mut bad_entry = image.clone();
        let clusters = verify_data_image(&image).expect("verify").clusters;
        let entry_index = clusters + 1;
        let offset = part + SECTOR_BYTES + entry_index as usize * 2;
        put_u16(&mut bad_entry, offset, 1);
        assert!(verify_data_image(&bad_entry).is_err());
    }
}
