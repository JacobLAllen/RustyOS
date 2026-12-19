//! Minimal ISO 9660 + El Torito (BIOS and EFI) image builder.
//!
//! Layout:
//! - LBA 16: Primary Volume Descriptor
//! - LBA 17: El Torito Boot Record Volume Descriptor
//! - LBA 18: Volume Descriptor Set Terminator
//! - LBA 19-20: path tables (root only)
//! - LBA 21: El Torito boot catalog (BIOS initial entry + EFI section, or
//!   EFI only when no BIOS boot image is supplied)
//! - LBA 22: root directory
//! - LBA 23..: README.TXT, root files (Limine config, kernel, initramfs,
//!   Limine BIOS stage 3), the EFI boot image (RUSTYOS.IMG), and the optional
//!   BIOS boot image (RUSTYOSB.IMG)
//!
//! UEFI firmware starts the EFI boot image, which runs Limine. Legacy BIOS
//! starts the BIOS boot image, which reads the rest of itself from the CD and
//! then finds `limine-bios.sys` in the ISO 9660 root. Both loaders read the
//! config (`/limine.conf`) and Linux payload from this ISO 9660 volume. File
//! identifiers may use relaxed lowercase ASCII names (for example
//! `limine.conf`, `vmlinuz.bin`). Keep the config name exactly `limine.conf`:
//! Limine asks for `/limine.conf`, and an 8.3-truncated `LIMINE.CON` fails.

const SECTOR: usize = 2048;
const PVD_LBA: u32 = 16;
const BRVD_LBA: u32 = 17;
const TERM_LBA: u32 = 18;
const PATH_L_LBA: u32 = 19;
const PATH_M_LBA: u32 = 20;
const CATALOG_LBA: u32 = 21;
const ROOT_LBA: u32 = 22;
const README_LBA: u32 = 23;
const README_NAME: &str = "README.TXT;1";
const BOOT_IMAGE_NAME: &str = "RUSTYOS.IMG;1";
const BIOS_BOOT_IMAGE_NAME: &str = "RUSTYOSB.IMG;1";

/// A file in the ISO 9660 root directory.
pub struct IsoFile<'a> {
    /// ISO 9660 identifier, for example `vmlinuz.bin` or `README.TXT;1`.
    pub name: &'a str,
    pub data: &'a [u8],
}

/// Inputs for an ISO image.
pub struct IsoOptions<'a> {
    pub volume_id: &'a str,
    pub readme: &'a str,
    /// Extra files stored flat in the root directory, in this order.
    pub files: &'a [IsoFile<'a>],
    /// El Torito EFI boot image. Length must be a multiple of 512 bytes and
    /// fit in the 16-bit El Torito sector count.
    pub boot_image: &'a [u8],
    /// Optional El Torito BIOS boot image. Length must be a non-zero multiple
    /// of 2048 bytes. The builder writes the El Torito Boot Information Table
    /// at offset 8 and appends the image to the ISO as `RUSTYOSB.IMG;1`.
    pub bios_boot_image: Option<&'a [u8]>,
}

fn both16(out: &mut [u8], value: u16) {
    out[0..2].copy_from_slice(&value.to_le_bytes());
    out[2..4].copy_from_slice(&value.to_be_bytes());
}

fn both32(out: &mut [u8], value: u32) {
    out[0..4].copy_from_slice(&value.to_le_bytes());
    out[4..8].copy_from_slice(&value.to_be_bytes());
}

fn dir_record(identifier: &[u8], extent: u32, size: u32, is_dir: bool) -> Vec<u8> {
    let padding = if identifier.len().is_multiple_of(2) {
        1
    } else {
        0
    };
    let mut record = vec![0u8; 33 + identifier.len() + padding];
    record[0] = record.len() as u8;
    record[1] = 0; // extended attribute record length
    both32(&mut record[2..10], extent);
    both32(&mut record[10..18], size);
    // Recording date: 2026-12-17 00:00:00 UTC (fixed for reproducibility).
    record[18..25].copy_from_slice(&[126, 12, 17, 0, 0, 0, 0]);
    record[25] = if is_dir { 0x02 } else { 0x00 };
    record[26] = 0; // file unit size
    record[27] = 0; // interleave gap size
    both16(&mut record[28..32], 1); // volume sequence number
    record[32] = identifier.len() as u8;
    record[33..33 + identifier.len()].copy_from_slice(identifier);
    record
}

fn write_sector(image: &mut [u8], lba: u32, data: &[u8]) {
    let offset = lba as usize * SECTOR;
    image[offset..offset + data.len()].copy_from_slice(data);
}

fn set_boot_entry(entry: &mut [u8], sectors: u16, load_lba: u32) {
    entry[..12].fill(0);
    entry[0] = 0x88; // bootable
    entry[1] = 0x00; // no emulation
    entry[6..8].copy_from_slice(&sectors.to_le_bytes());
    entry[8..12].copy_from_slice(&load_lba.to_le_bytes());
}

fn date17() -> [u8; 17] {
    let mut date = *b"2026121700000000\0";
    date[16] = 0;
    date
}

/// Write the El Torito Boot Information Table at offset 8 of a BIOS boot image.
/// The checksum is the little-endian sum of 32-bit words from offset 64 to EOF.
fn patch_bios_boot_info(image: &[u8], boot_lba: u32) -> Result<Vec<u8>, String> {
    let length = u32::try_from(image.len())
        .map_err(|_| "BIOS boot image is larger than 4 GiB".to_string())?;
    let mut patched = image.to_vec();
    let mut checksum = 0u32;
    for word in image[64..].as_chunks::<4>().0 {
        checksum = checksum.wrapping_add(u32::from_le_bytes(*word));
    }
    patched[8..12].copy_from_slice(&PVD_LBA.to_le_bytes());
    patched[12..16].copy_from_slice(&boot_lba.to_le_bytes());
    patched[16..20].copy_from_slice(&length.to_le_bytes());
    patched[20..24].copy_from_slice(&checksum.to_le_bytes());
    patched[24..64].fill(0);
    Ok(patched)
}

/// Build an ISO 9660 image with El Torito EFI and optional BIOS boot entries.
pub fn build_iso(options: &IsoOptions<'_>) -> Result<Vec<u8>, String> {
    let boot_image = options.boot_image;
    if boot_image.is_empty() {
        return Err("boot image is empty".to_string());
    }
    if !boot_image.len().is_multiple_of(512) {
        return Err("boot image length must be a multiple of 512 bytes".to_string());
    }
    let boot_sectors_512 = boot_image.len() / 512;
    if boot_sectors_512 > u16::MAX as usize {
        return Err(format!(
            "boot image is {boot_sectors_512} sectors, over the El Torito 16-bit sector limit (65535)"
        ));
    }
    if let Some(bios_boot_image) = options.bios_boot_image {
        if bios_boot_image.len() < SECTOR || !bios_boot_image.len().is_multiple_of(SECTOR) {
            return Err(format!(
                "BIOS boot image length must be a non-zero multiple of {SECTOR} bytes"
            ));
        }
        if bios_boot_image.len() / SECTOR > u32::MAX as usize {
            return Err("BIOS boot image has too many ISO sectors".to_string());
        }
    }

    for file in options.files {
        if file.name.is_empty() || file.name.len() > 30 {
            return Err(format!(
                "ISO file name '{}' must be 1..=30 bytes",
                file.name
            ));
        }
        if !file.name.bytes().all(|b| {
            b.is_ascii_uppercase()
                || b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || matches!(b, b'_' | b'-' | b'.' | b';')
        }) {
            return Err(format!(
                "ISO file name '{}' has characters outside A-Z, a-z, 0-9, '_', '-', '.', ';'",
                file.name
            ));
        }
    }

    let readme_bytes = options.readme.as_bytes();
    let readme_sectors = readme_bytes.len().max(1).div_ceil(SECTOR) as u32;
    let mut next_lba = README_LBA + readme_sectors;
    let mut file_lbas = Vec::with_capacity(options.files.len());
    for file in options.files {
        file_lbas.push(next_lba);
        next_lba += file.data.len().div_ceil(SECTOR) as u32;
    }
    let boot_lba = next_lba;
    let boot_iso_sectors = boot_image.len().div_ceil(SECTOR) as u32;
    next_lba += boot_iso_sectors;
    let bios_boot_lba = options.bios_boot_image.map(|bios_boot_image| {
        let lba = next_lba;
        next_lba += (bios_boot_image.len() / SECTOR) as u32;
        lba
    });
    let bios_boot_image = match (options.bios_boot_image, bios_boot_lba) {
        (Some(image), Some(lba)) => Some(patch_bios_boot_info(image, lba)?),
        _ => None,
    };
    let total_sectors = next_lba;
    let mut image = vec![0u8; total_sectors as usize * SECTOR];

    // Primary Volume Descriptor.
    let mut pvd = vec![0u8; SECTOR];
    pvd[0] = 1;
    pvd[1..6].copy_from_slice(b"CD001");
    pvd[6] = 1;
    pvd[8..40].fill(b' ');
    let mut volume_id = [b' '; 32];
    for (i, b) in options
        .volume_id
        .bytes()
        .filter(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_')
        .take(32)
        .enumerate()
    {
        volume_id[i] = b;
    }
    pvd[40..72].copy_from_slice(&volume_id);
    both32(&mut pvd[80..88], total_sectors);
    both16(&mut pvd[120..124], 1); // volume set size
    both16(&mut pvd[124..128], 1); // volume sequence number
    both16(&mut pvd[128..132], SECTOR as u16); // logical block size
    both32(&mut pvd[132..140], 10); // root-only path table size
    pvd[140..144].copy_from_slice(&PATH_L_LBA.to_le_bytes());
    pvd[148..152].copy_from_slice(&PATH_M_LBA.to_be_bytes());
    let root_record = dir_record(&[0u8], ROOT_LBA, SECTOR as u32, true);
    pvd[156..156 + root_record.len()].copy_from_slice(&root_record);
    for range in [190..318, 318..446, 446..574, 574..702] {
        pvd[range].fill(b' ');
    }
    let app = b"RUSTYOS M0 IMAGE BUILDER";
    pvd[574..574 + app.len()].copy_from_slice(app);
    for range in [702..739, 739..776, 776..813] {
        pvd[range].fill(b' ');
    }
    let stamp = date17();
    pvd[813..830].copy_from_slice(&stamp);
    pvd[830..847].copy_from_slice(&stamp);
    pvd[847..864].copy_from_slice(&stamp);
    pvd[864..881].copy_from_slice(&stamp);
    pvd[881] = 1; // file structure version
    write_sector(&mut image, PVD_LBA, &pvd);

    // El Torito Boot Record Volume Descriptor.
    let mut brvd = vec![0u8; SECTOR];
    brvd[0] = 0;
    brvd[1..6].copy_from_slice(b"CD001");
    brvd[6] = 1;
    let system_id = b"EL TORITO SPECIFICATION";
    brvd[7..7 + system_id.len()].copy_from_slice(system_id);
    brvd[71..75].copy_from_slice(&CATALOG_LBA.to_le_bytes());
    write_sector(&mut image, BRVD_LBA, &brvd);

    // Volume Descriptor Set Terminator.
    let mut term = vec![0u8; SECTOR];
    term[0] = 255;
    term[1..6].copy_from_slice(b"CD001");
    term[6] = 1;
    write_sector(&mut image, TERM_LBA, &term);

    // Root-only path tables.
    let mut path_l = vec![0u8; SECTOR];
    path_l[0] = 1;
    path_l[1] = 0;
    path_l[2..6].copy_from_slice(&ROOT_LBA.to_le_bytes());
    path_l[6..8].copy_from_slice(&1u16.to_le_bytes());
    path_l[8] = 0;
    write_sector(&mut image, PATH_L_LBA, &path_l);
    let mut path_m = vec![0u8; SECTOR];
    path_m[0] = 1;
    path_m[1] = 0;
    path_m[2..6].copy_from_slice(&ROOT_LBA.to_be_bytes());
    path_m[6..8].copy_from_slice(&1u16.to_be_bytes());
    path_m[8] = 0;
    write_sector(&mut image, PATH_M_LBA, &path_m);

    // El Torito boot catalog. With a BIOS image, the validation entry names
    // platform 0x00, the initial entry boots BIOS, and an EFI section follows.
    let mut catalog = vec![0u8; SECTOR];
    catalog[0] = 0x01; // validation entry header ID
    catalog[1] = if bios_boot_lba.is_some() {
        0x00 // platform ID: 80x86 BIOS
    } else {
        0xEF // platform ID: EFI
    };
    catalog[2..4].copy_from_slice(&0u16.to_le_bytes());
    let id: &[u8] = if bios_boot_lba.is_some() {
        b"RUSTYOS X86 BIOS"
    } else {
        b"RUSTYOS M0 UEFI"
    };
    catalog[4..4 + id.len()].copy_from_slice(id);
    catalog[30] = 0x55;
    catalog[31] = 0xAA;
    // Checksum: sum of 16 little-endian words, including the checksum, is 0.
    let mut sum: u16 = 0;
    for word in catalog[..32].as_chunks::<2>().0 {
        sum = sum.wrapping_add(u16::from_le_bytes([word[0], word[1]]));
    }
    let checksum = 0u16.wrapping_sub(sum);
    catalog[28..30].copy_from_slice(&checksum.to_le_bytes());

    if let Some(bios_lba) = bios_boot_lba {
        // Initial entry: BIOS no-emulation boot, load the first 2048 bytes.
        set_boot_entry(&mut catalog[32..64], 4, bios_lba);

        // Section header: last section, EFI platform, one section entry.
        catalog[64] = 0x91;
        catalog[65] = 0xEF;
        catalog[66..68].copy_from_slice(&1u16.to_le_bytes());
        let efi_id = b"RUSTYOS UEFI";
        catalog[68..68 + efi_id.len()].copy_from_slice(efi_id);

        // EFI section entry.
        set_boot_entry(&mut catalog[96..128], boot_sectors_512 as u16, boot_lba);
    } else {
        // Initial EFI entry when the image is EFI-only.
        set_boot_entry(&mut catalog[32..64], boot_sectors_512 as u16, boot_lba);
    }
    write_sector(&mut image, CATALOG_LBA, &catalog);

    // Root directory.
    let mut root = Vec::with_capacity(SECTOR);
    root.extend_from_slice(&dir_record(&[0u8], ROOT_LBA, SECTOR as u32, true));
    root.extend_from_slice(&dir_record(&[1u8], ROOT_LBA, SECTOR as u32, true));
    root.extend_from_slice(&dir_record(
        README_NAME.as_bytes(),
        README_LBA,
        readme_bytes.len() as u32,
        false,
    ));
    for (file, lba) in options.files.iter().zip(file_lbas.iter()) {
        root.extend_from_slice(&dir_record(
            file.name.as_bytes(),
            *lba,
            file.data.len() as u32,
            false,
        ));
    }
    root.extend_from_slice(&dir_record(
        BOOT_IMAGE_NAME.as_bytes(),
        boot_lba,
        boot_image.len() as u32,
        false,
    ));
    if let (Some(bios_lba), Some(bios_image)) = (bios_boot_lba, bios_boot_image.as_deref()) {
        root.extend_from_slice(&dir_record(
            BIOS_BOOT_IMAGE_NAME.as_bytes(),
            bios_lba,
            bios_image.len() as u32,
            false,
        ));
    }
    if root.len() > SECTOR {
        return Err("root directory does not fit in one ISO sector".to_string());
    }
    write_sector(&mut image, ROOT_LBA, &root);

    // README, root files, and boot image payloads.
    let readme_offset = README_LBA as usize * SECTOR;
    image[readme_offset..readme_offset + readme_bytes.len()].copy_from_slice(readme_bytes);
    for (file, lba) in options.files.iter().zip(file_lbas.iter()) {
        let offset = *lba as usize * SECTOR;
        image[offset..offset + file.data.len()].copy_from_slice(file.data);
    }
    let boot_offset = boot_lba as usize * SECTOR;
    image[boot_offset..boot_offset + boot_image.len()].copy_from_slice(boot_image);
    if let (Some(bios_lba), Some(bios_image)) = (bios_boot_lba, bios_boot_image.as_deref()) {
        write_sector(&mut image, bios_lba, bios_image);
    }

    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_boot_image() -> Vec<u8> {
        let mut data = vec![0u8; 4096];
        data[0..8].copy_from_slice(b"RUSTYBOT");
        data
    }

    fn sample_bios_boot_image() -> Vec<u8> {
        let mut data: Vec<u8> = (0..4096).map(|i| (i % 251) as u8).collect();
        data[0..8].copy_from_slice(b"RUSTYBIO");
        data
    }

    #[test]
    fn pvd_brvd_and_terminator_are_present() {
        let boot = sample_boot_image();
        let iso = build_iso(&IsoOptions {
            volume_id: "RUSTYOS_M0",
            readme: "hello RustyOS\n",
            files: &[],
            boot_image: &boot,
            bios_boot_image: None,
        })
        .expect("iso");
        assert_eq!(iso.len() % SECTOR, 0);
        let pvd = &iso[PVD_LBA as usize * SECTOR..];
        assert_eq!(pvd[0], 1);
        assert_eq!(&pvd[1..6], b"CD001");
        assert_eq!(&pvd[40..49], b"RUSTYOS_M");
        let space = u32::from_le_bytes(pvd[80..84].try_into().unwrap());
        let space_be = u32::from_be_bytes(pvd[84..88].try_into().unwrap());
        assert_eq!(space, space_be);
        assert_eq!(space as usize, iso.len() / SECTOR);

        let brvd = &iso[BRVD_LBA as usize * SECTOR..];
        assert_eq!(&brvd[1..6], b"CD001");
        assert!(brvd[7..].starts_with(b"EL TORITO SPECIFICATION"));
        assert_eq!(
            u32::from_le_bytes(brvd[71..75].try_into().unwrap()),
            CATALOG_LBA
        );
        let term = &iso[TERM_LBA as usize * SECTOR..];
        assert_eq!(term[0], 255);
        assert_eq!(&term[1..6], b"CD001");
    }

    #[test]
    fn boot_catalog_checksum_and_efi_entry_are_valid() {
        let boot = sample_boot_image();
        let iso = build_iso(&IsoOptions {
            volume_id: "RUSTYOS_M0",
            readme: "readme",
            files: &[],
            boot_image: &boot,
            bios_boot_image: None,
        })
        .expect("iso");
        let catalog = &iso[CATALOG_LBA as usize * SECTOR..];
        assert_eq!(catalog[0], 0x01);
        assert_eq!(catalog[1], 0xEF);
        assert_eq!(catalog[30], 0x55);
        assert_eq!(catalog[31], 0xAA);
        let mut sum: u16 = 0;
        for word in catalog[..32].as_chunks::<2>().0 {
            sum = sum.wrapping_add(u16::from_le_bytes([word[0], word[1]]));
        }
        assert_eq!(sum, 0, "validation checksum must sum to zero");
        let entry = &catalog[32..64];
        assert_eq!(entry[0], 0x88);
        assert_eq!(entry[1], 0x00);
        let sectors = u16::from_le_bytes(entry[6..8].try_into().unwrap());
        assert_eq!(sectors as usize, boot.len() / 512);
        let load_rba = u32::from_le_bytes(entry[8..12].try_into().unwrap());
        assert_eq!(load_rba, README_LBA + 1);
        let offset = load_rba as usize * SECTOR;
        assert_eq!(&iso[offset..offset + 8], b"RUSTYBOT");
    }

    #[test]
    fn dual_boot_catalog_has_bios_and_efi_entries() {
        let boot = sample_boot_image();
        let bios_boot = sample_bios_boot_image();
        let iso = build_iso(&IsoOptions {
            volume_id: "RUSTYOS_M0",
            readme: "readme",
            files: &[],
            boot_image: &boot,
            bios_boot_image: Some(&bios_boot),
        })
        .expect("iso");
        let catalog = &iso[CATALOG_LBA as usize * SECTOR..];
        assert_eq!(catalog[0], 0x01);
        assert_eq!(catalog[1], 0x00, "validation platform is BIOS");
        assert_eq!(catalog[30], 0x55);
        assert_eq!(catalog[31], 0xAA);
        let mut sum: u16 = 0;
        for word in catalog[..32].as_chunks::<2>().0 {
            sum = sum.wrapping_add(u16::from_le_bytes([word[0], word[1]]));
        }
        assert_eq!(sum, 0, "validation checksum must sum to zero");

        let efi_lba = README_LBA + 1;
        let bios_lba = efi_lba + (boot.len() / SECTOR) as u32;
        let bios_entry = &catalog[32..64];
        assert_eq!(bios_entry[0], 0x88);
        assert_eq!(bios_entry[1], 0x00);
        assert_eq!(u16::from_le_bytes(bios_entry[6..8].try_into().unwrap()), 4);
        assert_eq!(
            u32::from_le_bytes(bios_entry[8..12].try_into().unwrap()),
            bios_lba
        );

        assert_eq!(catalog[64], 0x91, "last section header");
        assert_eq!(catalog[65], 0xEF, "EFI section platform");
        assert_eq!(u16::from_le_bytes(catalog[66..68].try_into().unwrap()), 1);
        let efi_entry = &catalog[96..128];
        assert_eq!(efi_entry[0], 0x88);
        assert_eq!(efi_entry[1], 0x00);
        assert_eq!(
            u16::from_le_bytes(efi_entry[6..8].try_into().unwrap()) as usize,
            boot.len() / 512
        );
        assert_eq!(
            u32::from_le_bytes(efi_entry[8..12].try_into().unwrap()),
            efi_lba
        );
        assert_eq!(
            &iso[efi_lba as usize * SECTOR..efi_lba as usize * SECTOR + 8],
            b"RUSTYBOT"
        );
    }

    #[test]
    fn bios_boot_image_gets_boot_information_table() {
        let boot = sample_boot_image();
        let bios_boot = sample_bios_boot_image();
        let iso = build_iso(&IsoOptions {
            volume_id: "RUSTYOS_M0",
            readme: "readme",
            files: &[],
            boot_image: &boot,
            bios_boot_image: Some(&bios_boot),
        })
        .expect("iso");
        let bios_lba = README_LBA + 1 + (boot.len() / SECTOR) as u32;
        let offset = bios_lba as usize * SECTOR;
        let image = &iso[offset..offset + bios_boot.len()];
        assert_eq!(&image[0..8], b"RUSTYBIO");
        assert_eq!(
            u32::from_le_bytes(image[8..12].try_into().unwrap()),
            PVD_LBA
        );
        assert_eq!(
            u32::from_le_bytes(image[12..16].try_into().unwrap()),
            bios_lba
        );
        assert_eq!(
            u32::from_le_bytes(image[16..20].try_into().unwrap()),
            bios_boot.len() as u32
        );
        let expected: u32 = bios_boot[64..]
            .as_chunks::<4>()
            .0
            .iter()
            .fold(0u32, |sum, word| {
                sum.wrapping_add(u32::from_le_bytes(*word))
            });
        assert_eq!(
            u32::from_le_bytes(image[20..24].try_into().unwrap()),
            expected
        );
        assert!(image[24..64].iter().all(|&byte| byte == 0));
        let root = &iso[ROOT_LBA as usize * SECTOR..ROOT_LBA as usize * SECTOR + SECTOR];
        assert!(String::from_utf8_lossy(root).contains(BIOS_BOOT_IMAGE_NAME));
    }

    #[test]
    fn rejects_bad_bios_boot_image() {
        let boot = sample_boot_image();
        for bios_boot in [vec![0u8; 1024], vec![0u8; 2049], vec![0u8; 4097]] {
            let err = build_iso(&IsoOptions {
                volume_id: "T",
                readme: "r",
                files: &[],
                boot_image: &boot,
                bios_boot_image: Some(&bios_boot),
            });
            assert!(err.is_err());
        }
    }

    #[test]
    fn root_directory_lists_readme_and_boot_image() {
        let boot = sample_boot_image();
        let iso = build_iso(&IsoOptions {
            volume_id: "RUSTYOS_M0",
            readme: "readme",
            files: &[],
            boot_image: &boot,
            bios_boot_image: None,
        })
        .expect("iso");
        let root = &iso[ROOT_LBA as usize * SECTOR..ROOT_LBA as usize * SECTOR + SECTOR];
        let text = String::from_utf8_lossy(root);
        assert!(text.contains("README.TXT;1"));
        assert!(text.contains("RUSTYOS.IMG;1"));
    }

    #[test]
    fn root_directory_includes_extra_files() {
        let boot = sample_boot_image();
        let files = [
            IsoFile {
                name: "limine.conf",
                data: b"timeout: 0\n",
            },
            IsoFile {
                name: "vmlinuz.bin",
                data: b"kernel-payload",
            },
        ];
        let iso = build_iso(&IsoOptions {
            volume_id: "RUSTYOS_M0",
            readme: "readme",
            files: &files,
            boot_image: &boot,
            bios_boot_image: None,
        })
        .expect("iso");
        let root = &iso[ROOT_LBA as usize * SECTOR..ROOT_LBA as usize * SECTOR + SECTOR];
        let text = String::from_utf8_lossy(root);
        assert!(text.contains("limine.conf"));
        assert!(text.contains("vmlinuz.bin"));
        let conf_lba = README_LBA + 1;
        let conf = &iso[conf_lba as usize * SECTOR..];
        assert!(conf.starts_with(b"timeout: 0\n"));
        let kernel_lba = conf_lba + 1;
        let kernel = &iso[kernel_lba as usize * SECTOR..];
        assert!(kernel.starts_with(b"kernel-payload"));
    }

    #[test]
    fn rejects_unaligned_or_empty_boot_image() {
        let err = build_iso(&IsoOptions {
            volume_id: "T",
            readme: "r",
            files: &[],
            boot_image: &[],
            bios_boot_image: None,
        });
        assert!(err.is_err());
        let err = build_iso(&IsoOptions {
            volume_id: "T",
            readme: "r",
            files: &[],
            boot_image: &[1u8; 513],
            bios_boot_image: None,
        });
        assert!(err.is_err());
    }
}
