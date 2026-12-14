#[cfg(test)]
mod tests {
    use rustpak::{Pak, PakFileEntry, PakFileError};
    use std::error::Error;

    fn verify_pak_structure(pak: &Pak, expected_file_count: usize) {
        assert_eq!(pak.header.id, "PACK", "Header should have PACK magic");
        assert_eq!(
            pak.files.len(),
            expected_file_count,
            "File count should match expected"
        );
    }

    fn verify_binary_format(
        test_file: &str,
        expected_file_count: u32,
    ) -> Result<(), Box<dyn Error>> {
        let data = std::fs::read(test_file)?;

        assert!(data.len() >= 12, "Pak file too small for header");
        assert_eq!(&data[0..4], b"PACK", "File should start with PACK magic");

        let offset = u32::from_le_bytes(data[4..8].try_into()?);
        let size = u32::from_le_bytes(data[8..12].try_into()?);

        assert_eq!(
            size,
            expected_file_count * 64,
            "Size field should equal file count * 64"
        );

        let dir_start = offset as usize;
        for i in 0..expected_file_count {
            let base = dir_start + (i as usize) * 64;
            let name_buf = &data[base..base + 56];

            let nul_pos = name_buf.iter().position(|&c| c == b'\0').unwrap_or(56);
            let name = String::from_utf8_lossy(&name_buf[..nul_pos]);
            assert!(!name.is_empty(), "File {i} should have a valid name");

            let file_offset = u32::from_le_bytes(data[base + 56..base + 60].try_into()?);
            let file_size = u32::from_le_bytes(data[base + 60..base + 64].try_into()?);

            assert!(
                file_offset >= 12,
                "File offset {i} should be after header (>= 12)"
            );
            assert!(
                file_offset as usize + file_size as usize <= data.len(),
                "File {i} data should be within file bounds"
            );
        }

        Ok(())
    }

    fn raw_pak(entries: &[(&str, u32, u32)], payload: &[u8]) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(b"PACK");
        data.extend_from_slice(&12u32.to_le_bytes());
        let dir_size = u32::try_from(entries.len() * 64).unwrap();
        data.extend_from_slice(&dir_size.to_le_bytes());
        for (name, offset, size) in entries {
            let mut record = vec![0u8; 64];
            let name_bytes = name.as_bytes();
            record[..name_bytes.len()].copy_from_slice(name_bytes);
            record[56..60].copy_from_slice(&offset.to_le_bytes());
            record[60..64].copy_from_slice(&size.to_le_bytes());
            data.extend_from_slice(&record);
        }
        data.extend_from_slice(payload);
        data
    }

    #[test]
    fn pak_from_file() -> Result<(), Box<dyn Error>> {
        let pak = Pak::from_file("extras.pak".to_string())?;
        verify_pak_structure(&pak, 139);
        Ok(())
    }

    #[test]
    fn pak_add_file_and_verify_structure() -> Result<(), Box<dyn Error>> {
        let mut pak = Pak::new();
        pak.add_file(PakFileEntry::new("test.txt".to_string(), 12 + 64, b"Hi"))?;

        assert_eq!(pak.files.len(), 1, "Should have 1 file");
        assert_eq!(pak.files[0].name, "test.txt");
        assert_eq!(pak.files[0].size, 2);
        assert_eq!(pak.files[0].offset, 12 + 64);
        assert_eq!(pak.header.offset, 12);
        assert_eq!(pak.header.size, 64);
        assert_eq!(*pak.files[0].get_data(), vec![b'H', b'i']);

        Ok(())
    }

    #[test]
    fn pak_add_duplicate_file() -> Result<(), Box<dyn Error>> {
        let mut pak = Pak::new();
        pak.add_file(PakFileEntry::new("test.txt".to_string(), 0, b"H"))?;
        let result = pak.add_file(PakFileEntry::new("test.txt".to_string(), 0, b"H"));

        if result.is_err() {
            Ok(())
        } else {
            Err(Box::new(PakFileError {
                msg: "Failed".to_string(),
            }))
        }
    }

    #[test]
    fn pak_delete_file_and_verify_structure() -> Result<(), Box<dyn Error>> {
        let mut pak = Pak::new();
        pak.add_file(PakFileEntry::new("test.txt".to_string(), 0, b"H"))?;
        assert_eq!(pak.files.len(), 1);

        pak.remove_file("test.txt")?;
        assert_eq!(pak.files.len(), 0, "File should be removed");

        Ok(())
    }

    #[test]
    #[should_panic(expected = "file entry not found")]
    fn pak_delete_file_nonexisting() {
        let mut pak = Pak::new();
        pak.add_file(PakFileEntry::new("test.txt".to_string(), 0, b"H"))
            .unwrap();
        pak.remove_file("doesnotexist.txt").unwrap();
    }

    #[test]
    fn pak_save_and_verify_binary_format() -> Result<(), Box<dyn Error>> {
        let test_file = "test_save.pak";

        let mut pak = Pak::new();
        pak.add_file(PakFileEntry::new(
            "test.txt".to_string(),
            12 + 64,
            "Hello World".as_bytes(),
        ))?;
        pak.save(test_file.to_string())?;

        verify_binary_format(test_file, 1)?;

        let reloaded = Pak::from_file(test_file.to_string())?;
        verify_pak_structure(&reloaded, 1);
        assert_eq!(reloaded.files[0].name, "test.txt");
        assert_eq!(
            *reloaded.files[0].get_data(),
            "Hello World".as_bytes().to_vec()
        );

        std::fs::remove_file(test_file)?;
        Ok(())
    }

    #[test]
    fn pak_save_and_load() -> Result<(), Box<dyn Error>> {
        let test_string = "Hello World".as_bytes().to_vec();
        let test_file = "test.pak";

        let mut pak = Pak::new();
        pak.add_file(PakFileEntry::new(
            "test.txt".to_string(),
            12 + 64,
            &test_string,
        ))?;
        pak.save(test_file.to_string())?;

        let pak = Pak::from_file(test_file.to_string())?;
        verify_pak_structure(&pak, 1);

        let f = pak
            .files
            .iter()
            .find(|f| f.name == "test.txt")
            .ok_or_else(|| {
                Box::new(PakFileError {
                    msg: "File not found after save/load".to_string(),
                }) as Box<dyn Error>
            })?;

        assert_eq!(*f.get_data(), test_string);

        std::fs::remove_file(test_file)?;
        Ok(())
    }

    #[test]
    fn pak_multiple_files_save_and_verify() -> Result<(), Box<dyn Error>> {
        let test_file = "test_multi.pak";

        let data1 = "Content 1".as_bytes().to_vec();
        let data2 = "Content 2".as_bytes().to_vec();
        let data3 = "Content 3".as_bytes().to_vec();

        let mut pak = Pak::new();
        pak.add_file(PakFileEntry::new(
            "file1.txt".to_string(),
            12 + (3 * 64),
            &data1,
        ))?;
        pak.add_file(PakFileEntry::new(
            "file2.txt".to_string(),
            12 + (3 * 64) + u32::try_from(data1.len()).unwrap(),
            &data2,
        ))?;
        pak.add_file(PakFileEntry::new(
            "file3.txt".to_string(),
            12 + (3 * 64)
                + u32::try_from(data1.len()).unwrap()
                + u32::try_from(data2.len()).unwrap(),
            &data3,
        ))?;

        pak.save(test_file.to_string())?;

        verify_binary_format(test_file, 3)?;

        let reloaded = Pak::from_file(test_file.to_string())?;
        verify_pak_structure(&reloaded, 3);

        assert_eq!(reloaded.files[0].name, "file1.txt");
        assert_eq!(*reloaded.files[0].get_data(), data1);
        assert_eq!(reloaded.files[1].name, "file2.txt");
        assert_eq!(*reloaded.files[1].get_data(), data2);
        assert_eq!(reloaded.files[2].name, "file3.txt");
        assert_eq!(*reloaded.files[2].get_data(), data3);

        std::fs::remove_file(test_file)?;
        Ok(())
    }

    #[test]
    fn pak_roundtrip_preserves_integrity() -> Result<(), Box<dyn Error>> {
        let test_file = "test_roundtrip.pak";
        let original_data = b"This is test data with special chars: \x00\x01\x02\xff".to_vec();

        let mut pak = Pak::new();
        pak.add_file(PakFileEntry::new(
            "binary.dat".to_string(),
            12 + 64,
            &original_data,
        ))?;

        pak.save(test_file.to_string())?;

        let reloaded = Pak::from_file(test_file.to_string())?;
        verify_pak_structure(&reloaded, 1);

        let loaded_data = reloaded.files[0].get_data();
        assert_eq!(
            *loaded_data, original_data,
            "Binary data should be preserved"
        );

        std::fs::remove_file(test_file)?;
        Ok(())
    }

    #[test]
    fn pak_header_structure() -> Result<(), Box<dyn Error>> {
        let test_file = "test_header.pak";

        let mut pak = Pak::new();
        pak.add_file(PakFileEntry::new(
            "test.txt".to_string(),
            12 + 64,
            "Test".as_bytes(),
        ))?;

        pak.save(test_file.to_string())?;

        let data = std::fs::read(test_file)?;
        assert!(data.len() >= 12, "Header should be 12 bytes");

        assert_eq!(&data[0..4], b"PACK", "Magic bytes should be PACK");

        let offset = u32::from_le_bytes(data[4..8].try_into()?);
        assert_eq!(offset, 12, "Offset should point after header");

        std::fs::remove_file(test_file)?;
        Ok(())
    }

    #[test]
    fn pak_append_file_and_reload() -> Result<(), Box<dyn Error>> {
        let pak_file = "test_append.pak";
        let input_a = "test_append_a.txt";
        let input_b = "test_append_b.txt";

        let mut pak = Pak::new();
        pak.add_file(PakFileEntry::new("first.txt".to_string(), 0, b"first data"))?;
        pak.save(pak_file.to_string())?;

        std::fs::write(input_a, b"second data")?;
        std::fs::write(input_b, b"third data")?;

        let mut loaded = Pak::from_file(pak_file.to_string())?;
        loaded.append_file(input_a.to_string(), "second.txt")?;
        loaded.append_file(input_b.to_string(), "third.txt")?;
        loaded.save(pak_file.to_string())?;

        let reloaded = Pak::from_file(pak_file.to_string())?;
        verify_pak_structure(&reloaded, 3);
        verify_binary_format(pak_file, 3)?;
        assert_eq!(*reloaded.files[0].get_data(), b"first data");
        assert_eq!(reloaded.files[1].name, "second.txt");
        assert_eq!(*reloaded.files[1].get_data(), b"second data");
        assert_eq!(reloaded.files[2].name, "third.txt");
        assert_eq!(*reloaded.files[2].get_data(), b"third data");

        std::fs::remove_file(pak_file)?;
        std::fs::remove_file(input_a)?;
        std::fs::remove_file(input_b)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn pak_save_preserves_existing_permissions() -> Result<(), Box<dyn Error>> {
        use std::os::unix::fs::PermissionsExt;

        let test_file = "test_permissions.pak";
        let mut pak = Pak::new();
        pak.add_file(PakFileEntry::new("a.txt".to_string(), 0, b"one"))?;
        pak.save(test_file.to_string())?;
        std::fs::set_permissions(test_file, std::fs::Permissions::from_mode(0o600))?;

        pak.add_file(PakFileEntry::new("b.txt".to_string(), 0, b"two"))?;
        pak.save(test_file.to_string())?;

        let mode = std::fs::metadata(test_file)?.permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        std::fs::remove_file(test_file)?;
        Ok(())
    }

    #[test]
    fn pak_append_missing_file_errors() {
        let mut pak = Pak::new();
        let result = pak.append_file("test_missing_input_file.txt".to_string(), "missing.txt");
        assert!(result.is_err());
    }

    #[test]
    fn pak_rejects_malformed_input() -> Result<(), Box<dyn Error>> {
        let short_file = "test_short.pak";
        let bad_magic_file = "test_bad_magic.pak";
        let bad_dir_file = "test_bad_dir.pak";
        let bad_entry_file = "test_bad_entry.pak";

        std::fs::write(short_file, b"NO")?;
        assert!(Pak::from_file(short_file.to_string()).is_err());

        let mut bad_magic = Vec::new();
        bad_magic.extend_from_slice(b"NOPE");
        bad_magic.extend_from_slice(&12u32.to_le_bytes());
        bad_magic.extend_from_slice(&0u32.to_le_bytes());
        std::fs::write(bad_magic_file, bad_magic)?;
        assert!(Pak::from_file(bad_magic_file.to_string()).is_err());

        let mut bad_dir = Vec::new();
        bad_dir.extend_from_slice(b"PACK");
        bad_dir.extend_from_slice(&12u32.to_le_bytes());
        bad_dir.extend_from_slice(&64u32.to_le_bytes());
        std::fs::write(bad_dir_file, bad_dir)?;
        assert!(Pak::from_file(bad_dir_file.to_string()).is_err());

        let mut bad_entry = Vec::new();
        bad_entry.extend_from_slice(b"PACK");
        bad_entry.extend_from_slice(&12u32.to_le_bytes());
        bad_entry.extend_from_slice(&64u32.to_le_bytes());
        let mut record = vec![0u8; 64];
        record[0..5].copy_from_slice(b"x.txt");
        record[56..60].copy_from_slice(&u32::MAX.to_le_bytes());
        record[60..64].copy_from_slice(&1u32.to_le_bytes());
        bad_entry.extend_from_slice(&record);
        std::fs::write(bad_entry_file, bad_entry)?;
        assert!(Pak::from_file(bad_entry_file.to_string()).is_err());

        std::fs::remove_file(short_file)?;
        std::fs::remove_file(bad_magic_file)?;
        std::fs::remove_file(bad_dir_file)?;
        std::fs::remove_file(bad_entry_file)?;
        Ok(())
    }

    #[test]
    fn pak_rejects_invalid_entry_names() {
        let mut pak = Pak::new();
        assert!(pak
            .add_file(PakFileEntry::new("x".repeat(56), 0, b"hi"))
            .is_err());
        assert!(pak
            .add_file(PakFileEntry::new(String::new(), 0, b"hi"))
            .is_err());
        assert!(pak
            .add_file(PakFileEntry::new("bad\0name".to_string(), 0, b"hi"))
            .is_err());

        let mut out = Vec::new();
        let result = PakFileEntry::new("x".repeat(56), 0, b"hi").write_to(&mut out);
        assert!(result.is_err());
    }

    #[test]
    fn pak_rejects_duplicate_empty_and_overlapping_entries() -> Result<(), Box<dyn Error>> {
        let duplicate = "test_dup_entry.pak";
        let empty = "test_empty_name.pak";
        let overlap = "test_overlap.pak";

        std::fs::write(
            duplicate,
            raw_pak(&[("a.txt", 12 + 128, 1), ("a.txt", 12 + 129, 1)], b"ab"),
        )?;
        assert!(Pak::from_file(duplicate.to_string()).is_err());

        std::fs::write(empty, raw_pak(&[("", 12 + 64, 1)], b"a"))?;
        assert!(Pak::from_file(empty.to_string()).is_err());

        std::fs::write(
            overlap,
            raw_pak(&[("a.txt", 12 + 128, 3), ("b.txt", 12 + 129, 3)], b"abcd"),
        )?;
        assert!(Pak::from_file(overlap.to_string()).is_err());

        std::fs::remove_file(duplicate)?;
        std::fs::remove_file(empty)?;
        std::fs::remove_file(overlap)?;
        Ok(())
    }

    #[test]
    fn entry_save_to_rejects_traversal() -> Result<(), Box<dyn Error>> {
        let entry = PakFileEntry::new("safe.txt".to_string(), 0, b"data");
        assert!(entry.save_to("../escape.txt", true).is_err());
        assert!(entry.save_to("/escape.txt", true).is_err());

        let subdir = "test_extract_subdir";
        let dest = format!("{subdir}/out.txt");
        let saved = entry.save_to(&dest, true)?;
        assert_eq!(saved, dest);
        assert_eq!(std::fs::read(&dest)?, b"data");
        std::fs::remove_file(&dest)?;
        std::fs::remove_dir(subdir)?;
        Ok(())
    }

    #[test]
    fn entry_save_to_without_full_path_uses_filename() -> Result<(), Box<dyn Error>> {
        let entry = PakFileEntry::new("safe.txt".to_string(), 0, b"data");
        let saved = entry.save_to("some/dir/out.txt", false)?;
        assert_eq!(saved, "out.txt");
        assert_eq!(std::fs::read("out.txt")?, b"data");
        std::fs::remove_file("out.txt")?;
        Ok(())
    }

    #[test]
    fn entry_save_to_replaces_atomically() -> Result<(), Box<dyn Error>> {
        let dest = "test_atomic_out.txt";
        let entry_old = PakFileEntry::new("safe.txt".to_string(), 0, b"old");
        let entry_new = PakFileEntry::new("safe.txt".to_string(), 0, b"new");

        entry_old.save_to(dest, true)?;
        entry_new.save_to(dest, true)?;
        assert_eq!(std::fs::read(dest)?, b"new");
        std::fs::remove_file(dest)?;

        let dir = "test_atomic_dir";
        std::fs::create_dir(dir)?;
        assert!(entry_new.save_to(dir, true).is_err());
        let leftovers = std::fs::read_dir(".")?
            .filter_map(std::result::Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".test_atomic_dir.")
            })
            .count();
        assert_eq!(leftovers, 0);
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn entry_save_to_rejects_symlinked_parent() -> Result<(), Box<dyn Error>> {
        let target = "test_symlink_target";
        let link = "test_symlink_link";
        std::fs::create_dir(target)?;
        std::os::unix::fs::symlink(target, link)?;
        let entry = PakFileEntry::new("safe.txt".to_string(), 0, b"data");

        let result = entry.save_to(&format!("{link}/out.txt"), true);
        assert!(result.is_err());
        assert!(!std::path::Path::new(target).join("out.txt").exists());

        std::fs::remove_file(link)?;
        std::fs::remove_dir(target)?;
        Ok(())
    }

    #[cfg(feature = "cli")]
    #[test]
    fn cli_create_append_remove_and_extract_all() -> Result<(), Box<dyn Error>> {
        let bin = env!("CARGO_BIN_EXE_rustpak");
        let dir = std::env::temp_dir().join(format!("rustpak-cli-features-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let pak_path = dir.join("new.pak");
        std::fs::write(dir.join("input.txt"), b"hello")?;

        let status = std::process::Command::new(bin)
            .current_dir(&dir)
            .arg("create")
            .arg(&pak_path)
            .status()?;
        assert!(status.success());

        let status = std::process::Command::new(bin)
            .current_dir(&dir)
            .arg("create")
            .arg(&pak_path)
            .status()?;
        assert!(!status.success());

        let status = std::process::Command::new(bin)
            .current_dir(&dir)
            .arg("append")
            .arg(&pak_path)
            .arg("input.txt")
            .args(["--as", "sub/renamed.txt"])
            .status()?;
        assert!(status.success());
        let pak = Pak::from_file(pak_path.to_string_lossy().into_owned())?;
        assert_eq!(pak.files.len(), 1);
        assert_eq!(pak.files[0].name, "sub/renamed.txt");
        assert_eq!(*pak.files[0].get_data(), b"hello");

        let status = std::process::Command::new(bin)
            .current_dir(&dir)
            .arg("remove")
            .arg(&pak_path)
            .arg("sub/renamed.txt")
            .status()?;
        assert!(status.success());
        let pak = Pak::from_file(pak_path.to_string_lossy().into_owned())?;
        assert!(pak.files.is_empty());

        let mut pak = Pak::new();
        pak.add_file(PakFileEntry::new("a.txt".to_string(), 0, b"alpha"))?;
        pak.add_file(PakFileEntry::new("sub/b.txt".to_string(), 0, b"beta"))?;
        let all_pak = dir.join("all.pak");
        pak.save(all_pak.to_string_lossy().into_owned())?;

        let status = std::process::Command::new(bin)
            .current_dir(&dir)
            .arg("extract")
            .arg(&all_pak)
            .args(["--all", "outdir/", "-r"])
            .status()?;
        assert!(status.success());
        assert_eq!(std::fs::read(dir.join("outdir/a.txt"))?, b"alpha");
        assert_eq!(std::fs::read(dir.join("outdir/sub/b.txt"))?, b"beta");

        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }

    #[cfg(feature = "cli")]
    #[test]
    fn cli_extract_honors_outfile_and_exit_status() -> Result<(), Box<dyn Error>> {
        let bin = env!("CARGO_BIN_EXE_rustpak");
        let dir = std::env::temp_dir().join(format!("rustpak-cli-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let pak_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("extras.pak");

        let status = std::process::Command::new(bin)
            .current_dir(&dir)
            .arg("extract")
            .arg(&pak_path)
            .args(["credits.txt", "nested/out.txt"])
            .status()?;
        assert!(status.success());
        assert!(dir.join("nested/out.txt").is_file());

        let status = std::process::Command::new(bin)
            .current_dir(&dir)
            .arg("extract")
            .arg(&pak_path)
            .args(["credits.txt", "outdir/", "-r"])
            .status()?;
        assert!(status.success());
        assert!(dir.join("outdir/credits.txt").is_file());

        let status = std::process::Command::new(bin)
            .current_dir(&dir)
            .args(["list", "missing.pak"])
            .status()?;
        assert!(!status.success());

        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
}
