//! ADR 0039: the small dependencies that ktav implements itself.

use ktav_fonts::base64::STANDARD;
use ktav_fonts::deflate;
use ktav_fonts::sha256::{self, Sha256};
use ktav_fonts::tempfile::{self, Builder, NamedTempFile};
use ktav_fonts::zip::{CompressionMethod, ZipArchive, ZipWriter, write::FileOptions};
use std::{
    fs,
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
    path::Path,
    process::Command,
};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/adr0039");

fn hex(bytes: [u8; 32]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A fixed-seed xorshift generator, so the inputs are the same on every run.
fn random_bytes(len: usize, seed: u64) -> Vec<u8> {
    std::iter::successors(Some(seed), |state| {
        let state = state ^ (state << 13);
        let state = state ^ (state >> 7);
        Some(state ^ (state << 17))
    })
    .skip(1)
    .take(len)
    .map(|state| (state >> 24) as u8)
    .collect()
}

fn write_zip(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in members {
        writer.start_file(*name, FileOptions::default()).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn read_member(archive: &mut ZipArchive<impl Read + Seek>, index: usize) -> (String, Vec<u8>) {
    let mut file = archive.by_index(index).unwrap();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    (file.name().to_owned(), bytes)
}

fn read_all(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..archive.len())
        .map(|index| read_member(&mut archive, index))
        .collect()
}

fn find(bytes: &[u8], signature: u32) -> Vec<usize> {
    bytes
        .windows(4)
        .enumerate()
        .filter(|(_, window)| *window == signature.to_le_bytes())
        .map(|(offset, _)| offset)
        .collect()
}

const ZIP64_END: u32 = 0x0606_4b50;
const ZIP64_LOCATOR: u32 = 0x0706_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;

fn unzip_test(path: &Path) {
    if let Ok(output) = Command::new("unzip").arg("-t").arg(path).output() {
        assert!(
            output.status.success(),
            "unzip -t {}: {}{}",
            path.display(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

// I1

#[test]
fn adr0039_i1_matches_the_nist_examples() {
    assert_eq!(
        hex(sha256::digest(b"")),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        hex(sha256::digest(b"abc")),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        hex(sha256::digest(
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
        )),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
    let mut hash = Sha256::new();
    for _ in 0..1_000_000 {
        hash.update(b"a");
    }
    assert_eq!(
        hex(hash.finalize()),
        "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
    );
    assert_eq!(
        ktav_fonts::sha256(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn adr0039_i1_matches_sha2_at_padding_boundaries() {
    // Computed with sha2 0.10.9 before the dependency was removed.
    for (count, expected) in [
        (
            55,
            "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318",
        ),
        (
            56,
            "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a",
        ),
        (
            63,
            "7d3e74a05d7db15bce4ad9ec0658ea98e3f06eeecf16b4c6fff2da457ddc2f34",
        ),
        (
            64,
            "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb",
        ),
        (
            65,
            "635361c48bb9eab14198e76ea8ab7f1a41685d6ad62aa9146d301d4f17eb0ae0",
        ),
    ] {
        assert_eq!(hex(sha256::digest(vec![b'a'; count])), expected, "{count}");
    }
}

#[test]
fn adr0039_i1_split_updates_equal_one_update() {
    let input = random_bytes(1000, 1);
    let whole = sha256::digest(&input);
    for size in [1, 7] {
        let mut hash = Sha256::new();
        input.chunks(size).for_each(|chunk| hash.update(chunk));
        assert_eq!(hash.finalize(), whole, "{size}");
    }
}

// I2

fn assert_round_trip(input: &[u8]) {
    let compressed = deflate::compress(input);
    let n = input.len();
    let bound = n + 5 * n.div_ceil(65_535) + 5;
    assert!(compressed.len() <= bound, "{} > {bound}", compressed.len());
    assert_eq!(
        sofel_inflate::deflate(&compressed, n).unwrap(),
        input,
        "length {n}"
    );
}

#[test]
fn adr0039_i2_round_trips_boundary_lengths() {
    assert_round_trip(b"");
    assert_round_trip(b"x");
    assert_round_trip(&random_bytes(32 * 1024, 2));
    assert_round_trip(&random_bytes(32 * 1024 + 1, 3));
    let text = b"the quick brown fox jumps over the lazy dog. ".repeat(1500);
    assert_round_trip(&text);
    assert!(deflate::compress(&text).len() < text.len() / 10);
}

#[test]
fn adr0039_i2_round_trips_random_and_repeated_mebibytes() {
    assert_round_trip(&random_bytes(1 << 20, 4));
    let same = vec![0x5a; 1 << 20];
    assert_round_trip(&same);
    assert!(deflate::compress(&same).len() < 10_000);
}

// I3

#[test]
fn adr0039_i3_reads_an_archive_without_members() {
    let bytes = write_zip(&[]);
    assert!(read_all(&bytes).is_empty());
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("empty.zip");
    fs::write(&path, &bytes).unwrap();
    // Info-ZIP reports an empty archive with a warning, not an error.
    assert_eq!(ZipArchive::new(Cursor::new(&bytes)).unwrap().len(), 0);
}

#[test]
fn adr0039_i3_reads_back_written_members() {
    let large = random_bytes(1 << 20, 5);
    let members: [(&str, &[u8]); 4] = [
        ("empty.txt", b""),
        ("large.bin", &large),
        ("日本語/名前.txt", "こんにちは".as_bytes()),
        ("text.txt", b"hello hello hello hello"),
    ];
    let bytes = write_zip(&members);
    let read = read_all(&bytes);
    assert_eq!(
        read,
        members
            .iter()
            .map(|(name, data)| (name.to_string(), data.to_vec()))
            .collect::<Vec<_>>()
    );
    let mut stored = ZipWriter::new(Cursor::new(Vec::new()));
    let options = FileOptions::default().compression_method(CompressionMethod::Stored);
    stored.start_file("stored.txt", options).unwrap();
    stored.write_all(b"stored data").unwrap();
    let stored = stored.finish().unwrap().into_inner();
    assert_eq!(
        read_all(&stored),
        vec![("stored.txt".to_owned(), b"stored data".to_vec())]
    );

    let dir = tempfile::tempdir().unwrap();
    for (name, bytes) in [("members.zip", &bytes), ("stored.zip", &stored)] {
        let path = dir.path().join(name);
        fs::write(&path, bytes).unwrap();
        unzip_test(&path);
    }
}

// I4

#[test]
fn adr0039_i4_rejects_a_member_with_a_changed_crc() {
    let bytes = write_zip(&[("a.txt", b"alpha"), ("b.txt", b"beta")]);
    let central = find(&bytes, CENTRAL)[0];
    let mut changed = bytes.clone();
    changed[central + 16] ^= 1;
    let mut archive = ZipArchive::new(Cursor::new(changed)).unwrap();
    assert!(archive.by_name("a.txt").is_err());
    assert_eq!(read_member(&mut archive, 1).1, b"beta");
}

#[test]
fn adr0039_i4_rejects_a_member_with_a_zeroed_local_signature() {
    let bytes = write_zip(&[("a.txt", b"alpha"), ("b.txt", b"beta")]);
    let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let header = archive.by_name("b.txt").unwrap().header_start() as usize;
    let mut changed = bytes.clone();
    changed[header..header + 4].fill(0);
    let mut archive = ZipArchive::new(Cursor::new(changed)).unwrap();
    assert!(archive.by_name("b.txt").is_err());
    assert_eq!(read_member(&mut archive, 0).1, b"alpha");
}

// I5, I8, I9

#[test]
fn adr0039_i5_temporary_files_and_directories_are_removed_on_drop() {
    let root = tempfile::tempdir().unwrap();
    let file = NamedTempFile::new_in(root.path()).unwrap();
    let file_path = file.path().to_owned();
    assert!(file_path.is_file());
    drop(file);
    assert!(!file_path.exists());

    let directory = tempfile::tempdir_in(root.path()).unwrap();
    let directory_path = directory.path().to_owned();
    fs::write(directory_path.join("inner"), b"x").unwrap();
    drop(directory);
    assert!(!directory_path.exists());

    let built = Builder::new()
        .prefix(".ktav-test-")
        .tempdir_in(root.path())
        .unwrap();
    let built_path = built.path().to_owned();
    assert!(
        built_path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with(".ktav-test-")
    );
    drop(built);
    assert!(!built_path.exists());
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
}

#[test]
fn adr0039_i5_persisted_and_kept_paths_remain() {
    let root = tempfile::tempdir().unwrap();
    let mut file = NamedTempFile::new_in(root.path()).unwrap();
    file.write_all(b"persisted").unwrap();
    let target = root.path().join("persisted");
    let mut persisted = file.persist(&target).unwrap();
    persisted.rewind().unwrap();
    let mut text = String::new();
    persisted.read_to_string(&mut text).unwrap();
    assert_eq!(text, "persisted");

    let mut overwrite = NamedTempFile::new_in(root.path()).unwrap();
    overwrite.write_all(b"replaced").unwrap();
    overwrite.persist(&target).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"replaced");

    let kept = tempfile::tempdir_in(root.path()).unwrap().keep();
    assert!(kept.is_dir());
    let names = fs::read_dir(root.path()).unwrap().count();
    assert_eq!(names, 2);
}

#[test]
fn adr0039_i5_dropping_a_moved_directory_does_not_panic() {
    let root = tempfile::tempdir().unwrap();
    let staging = Builder::new()
        .prefix(".staging-")
        .tempdir_in(root.path())
        .unwrap();
    fs::write(staging.path().join("0"), b"x").unwrap();
    let entry = root.path().join("entry");
    fs::rename(staging.path(), &entry).unwrap();
    drop(staging);
    assert_eq!(fs::read(entry.join("0")).unwrap(), b"x");
}

#[test]
fn adr0039_i8_persist_noclobber_keeps_an_existing_target() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("target");
    fs::write(&target, b"original").unwrap();
    let mut file = NamedTempFile::new_in(root.path()).unwrap();
    file.write_all(b"new").unwrap();
    let error = file.persist_noclobber(&target).unwrap_err();
    assert_eq!(error.error.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&target).unwrap(), b"original");
    let returned = error.file.path().to_owned();
    assert!(returned.is_file());
    drop(error);
    assert!(!returned.exists());

    let mut file = NamedTempFile::new_in(root.path()).unwrap();
    file.write_all(b"fresh").unwrap();
    let fresh = root.path().join("fresh");
    file.persist_noclobber(&fresh).unwrap();
    assert_eq!(fs::read(&fresh).unwrap(), b"fresh");
}

#[cfg(unix)]
#[test]
fn adr0039_i9_named_temporary_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let file = NamedTempFile::new_in(root.path()).unwrap();
    let mode = fs::metadata(file.path()).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(
        file.as_file().metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
}

// I7

fn empty_members(count: usize) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..count {
        writer
            .start_file(format!("{index}"), FileOptions::default())
            .unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn adr0039_i7_writes_zip64_records_from_65535_members() {
    let below = empty_members(65_534);
    assert!(find(&below, ZIP64_END).is_empty());
    assert_eq!(ZipArchive::new(Cursor::new(&below)).unwrap().len(), 65_534);

    let at = empty_members(65_535);
    assert_eq!(find(&at, ZIP64_END).len(), 1);
    assert_eq!(find(&at, ZIP64_LOCATOR).len(), 1);
    let mut archive = ZipArchive::new(Cursor::new(&at)).unwrap();
    assert_eq!(archive.len(), 65_535);
    assert_eq!(read_member(&mut archive, 65_534).0, "65534");
    assert_eq!(archive.file_names().count(), 65_535);
}

fn write_at(position: u64) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("offset.zip");
    let mut file = fs::File::create(&path).unwrap();
    file.seek(SeekFrom::Start(position)).unwrap();
    let mut writer = ZipWriter::new(file);
    writer.start_file("member", FileOptions::default()).unwrap();
    writer.write_all(b"member at a large offset").unwrap();
    writer.finish().unwrap();
    (dir, path)
}

fn tail(path: &Path, position: u64) -> Vec<u8> {
    let mut file = fs::File::open(path).unwrap();
    file.seek(SeekFrom::Start(position)).unwrap();
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).unwrap();
    bytes
}

fn central_extra_length(tail: &[u8]) -> u16 {
    let central = find(tail, CENTRAL)[0];
    u16::from_le_bytes([tail[central + 30], tail[central + 31]])
}

#[test]
fn adr0039_i7_member_below_the_zip64_offset_has_no_extension() {
    let (_dir, path) = write_at(0xFFFF_FFFE);
    let tail = tail(&path, 0xFFFF_FFFE);
    assert_eq!(central_extra_length(&tail), 0);
    let mut archive = ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
    let mut file = archive.by_name("member").unwrap();
    assert_eq!(file.header_start(), 0xFFFF_FFFE);
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "member at a large offset");
}

#[test]
fn adr0039_i7_member_at_the_zip64_offset_has_an_extension() {
    let (_dir, path) = write_at(0xFFFF_FFFF);
    let tail = tail(&path, 0xFFFF_FFFF);
    assert_eq!(central_extra_length(&tail), 12);
    assert_eq!(find(&tail, ZIP64_END).len(), 1);
    let mut archive = ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
    let mut file = archive.by_name("member").unwrap();
    assert_eq!(file.header_start(), 0xFFFF_FFFF);
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "member at a large offset");
}

// I10

#[test]
fn adr0039_i10_writing_the_same_members_twice_gives_the_same_bytes() {
    let font = random_bytes(100_000, 6);
    let members: [(&str, &[u8]); 3] = [
        ("fonts/a.ttf", &font),
        ("documents/OFL.txt", b"license text license text"),
        ("index.json", b"{}"),
    ];
    let options = FileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(6))
        .last_modified_time(Default::default())
        .unix_permissions(0o644);
    let write = || {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in members {
            writer.start_file(name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    };
    assert_eq!(write(), write());
}

// I13

#[test]
fn adr0039_i13_reads_names_written_by_zip_0_6_6() {
    let bytes = fs::read(Path::new(FIXTURES).join("zip066-names.zip")).unwrap();
    let mut archive = ZipArchive::new(Cursor::new(&bytes)).unwrap();
    // Read with zip 0.6.6 before the dependency was removed.
    let mut names = archive.file_names().map(str::to_owned).collect::<Vec<_>>();
    names.sort();
    assert_eq!(names, ["a.txt", "dir/", "dup.txt", "日本語/名前.txt"]);
    assert_eq!(archive.len(), 5);
    let expected = [
        ("a.txt", false, 0o100644, "alpha"),
        ("日本語/名前.txt", false, 0o100644, "こんにちは"),
        ("dup.txt", false, 0o100644, "first"),
        ("dir/", true, 0o40755, ""),
        ("dup.txt", false, 0o100644, "second"),
    ];
    for (index, (name, is_dir, mode, text)) in expected.into_iter().enumerate() {
        let mut file = archive.by_index(index).unwrap();
        assert_eq!(file.name(), name);
        assert_eq!(file.is_dir(), is_dir);
        assert_eq!(file.is_file(), !is_dir);
        assert_eq!(file.unix_mode(), Some(mode));
        let mut read = String::new();
        file.read_to_string(&mut read).unwrap();
        assert_eq!(read, text);
    }
    let mut duplicate = String::new();
    archive
        .by_name("dup.txt")
        .unwrap()
        .read_to_string(&mut duplicate)
        .unwrap();
    assert_eq!(duplicate, "second");
    assert!(archive.by_name("missing").is_err());
}

#[test]
fn adr0039_i13_reads_65535_members_without_zip64_records() {
    let written = empty_members(65_535);
    let end = written.len() - 22;
    let zip64 = find(&written, ZIP64_END)[0];
    assert_eq!(find(&written, ZIP64_LOCATOR)[0], end - 20);
    let stripped = [&written[..zip64], &written[end..]].concat();
    assert!(find(&stripped, ZIP64_END).is_empty());
    let count = find(&stripped, END)[0] + 8;
    assert_eq!(&stripped[count..count + 4], [0xff, 0xff, 0xff, 0xff]);
    let mut archive = ZipArchive::new(Cursor::new(&stripped)).unwrap();
    assert_eq!(archive.len(), 65_535);
    assert_eq!(read_member(&mut archive, 0).0, "0");
    assert_eq!(read_member(&mut archive, 65_534).0, "65534");
}

fn rename_bytes(bytes: &mut [u8], from: &[u8], to: &[u8]) {
    let positions = bytes
        .windows(from.len())
        .enumerate()
        .filter(|(_, window)| *window == from)
        .map(|(offset, _)| offset)
        .collect::<Vec<_>>();
    assert_eq!(positions.len(), 2);
    positions
        .into_iter()
        .for_each(|offset| bytes[offset..offset + to.len()].copy_from_slice(to));
}

#[test]
fn adr0039_i13_decodes_names_without_the_utf8_flag_as_cp437() {
    let mut bytes = write_zip(&[("é.txt", b"accent")]);
    let local = find(&bytes, 0x0403_4b50)[0];
    let central = find(&bytes, CENTRAL)[0];
    assert_ne!(bytes[local + 7] & 0x08, 0);
    bytes[local + 7] &= !0x08;
    bytes[central + 9] &= !0x08;
    let read = read_all(&bytes);
    assert_eq!(read, vec![("├⌐.txt".to_owned(), b"accent".to_vec())]);
}

#[test]
fn adr0039_i13_names_ending_in_a_backslash_are_directories() {
    let mut bytes = write_zip(&[("folderX", b"")]);
    rename_bytes(&mut bytes, b"folderX", b"folder\\");
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let file = archive.by_index(0).unwrap();
    assert_eq!(file.name(), "folder\\");
    assert!(file.is_dir());
    assert!(!file.is_file());
}

#[test]
fn adr0039_i13_reads_info_zip_archives() {
    let descriptor = fs::read(Path::new(FIXTURES).join("infozip-data-descriptor.zip")).unwrap();
    assert_ne!(descriptor[6] & 0x08, 0);
    assert_eq!(
        read_all(&descriptor),
        vec![(
            "-".to_owned(),
            b"hello from stdin, hello from stdin, hello\n".to_vec()
        )]
    );
    let comment = fs::read(Path::new(FIXTURES).join("infozip-comment.zip")).unwrap();
    assert_eq!(
        read_all(&comment),
        vec![
            ("one.txt".to_owned(), b"first file\n".to_vec()),
            ("two.txt".to_owned(), b"second file\n".to_vec()),
        ]
    );
}

#[test]
fn adr0039_i11_matches_the_rfc_4648_examples() {
    for (bytes, text) in [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(STANDARD.encode(bytes), text, "{bytes:?}");
        assert_eq!(STANDARD.decode(text).unwrap(), bytes.as_bytes(), "{text:?}");
    }
}

#[test]
fn adr0039_i11_round_trips_every_byte_value() {
    for len in 0..=300 {
        let bytes = random_bytes(len, 0x15b6 + len as u64);
        assert_eq!(
            STANDARD.decode(STANDARD.encode(&bytes)).unwrap(),
            bytes,
            "{len}"
        );
    }
    let all: Vec<u8> = (0..=255).collect();
    let text = STANDARD.encode(&all);
    assert!(text.ends_with("+/w=="), "{text}");
    assert_eq!(STANDARD.decode(text).unwrap(), all);
}

#[test]
fn adr0039_i11_rejects_bad_padding_and_characters() {
    for text in [
        "Zg=", "Zg", "Z!==", "Z", "Zg==Zg==", "=Zg=", "Zm9v\n", "Zm-_", "Zh==",
    ] {
        assert!(STANDARD.decode(text).is_err(), "{text:?}");
    }
}

/// The regular files of a tar fixture written by GNU tar 1.35, with their contents.
fn tar_files(name: &str) -> Vec<(String, Vec<u8>)> {
    let bytes = fs::read(Path::new(FIXTURES).join(name)).unwrap();
    ktav_fonts::tar::Archive::new(Cursor::new(bytes))
        .files()
        .map(|entry| entry.unwrap())
        .collect()
}

#[test]
fn adr0039_i14_reads_ustar_pax_and_gnu_names_alike() {
    let hundred = format!("d/{}", "a".repeat(98));
    let hundred_one = format!("d/{}", "b".repeat(99));
    let long = format!("e/{}", "c".repeat(101));
    assert_eq!(hundred.len(), 100);
    assert_eq!(hundred_one.len(), 101);
    let ustar = vec![
        (hundred_one.clone(), b"hundred and one\n".to_vec()),
        (hundred.clone(), b"hundred\n".to_vec()),
    ];
    // Directories and the symbolic link are skipped.
    assert_eq!(tar_files("ustar.tar"), ustar);
    let mut extended = ustar;
    extended.push((long, b"long basename\n".to_vec()));
    assert_eq!(tar_files("pax.tar"), extended);
    assert_eq!(tar_files("gnu.tar"), extended);
}

#[test]
fn adr0039_i14_rejects_bad_checksums_and_unsafe_names() {
    let read = |bytes: Vec<u8>| -> Vec<Result<(String, Vec<u8>), String>> {
        ktav_fonts::tar::Archive::new(Cursor::new(bytes))
            .files()
            .map(|entry| entry.map_err(|error| error.to_string()))
            .collect()
    };
    let mut bytes = fs::read(Path::new(FIXTURES).join("ustar.tar")).unwrap();
    // The first header is the directory `d/`; corrupt its name.
    bytes[0] ^= 1;
    assert!(read(bytes).iter().any(Result::is_err));

    let header = |name: &str| {
        let mut block = [0_u8; 512];
        block[..name.len()].copy_from_slice(name.as_bytes());
        block[100..107].copy_from_slice(b"0000644");
        block[124..135].copy_from_slice(b"00000000000");
        block[156] = b'0';
        block[257..263].copy_from_slice(b"ustar\0");
        block[263..265].copy_from_slice(b"00");
        block[148..156].copy_from_slice(b"        ");
        let sum: u32 = block.iter().map(|byte| u32::from(*byte)).sum();
        block[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        let mut tar = block.to_vec();
        tar.extend([0; 1024]);
        tar
    };
    assert_eq!(
        read(header("plain.txt")),
        [Ok(("plain.txt".to_owned(), Vec::new()))]
    );
    for name in ["../escape.txt", "a/../../b", "/etc/passwd"] {
        assert!(read(header(name)).iter().any(Result::is_err), "{name}");
    }
}
