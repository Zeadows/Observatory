//! Upload storage and file reading, against LOCAL's `uploads.js` and `files/read.js`.

use super::*;
use crate::ids::{iso_timestamp, random_u64};
use std::time::Duration;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "observatory-uploads-{}-{:016x}",
            std::process::id(),
            random_u64()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A minimal PNG header: magic, IHDR length and name, width and height.
pub(crate) fn png(width: u32, height: u32) -> Vec<u8> {
    let mut b = PNG_MAGIC.to_vec();
    b.extend_from_slice(&[0, 0, 0, 13]);
    b.extend_from_slice(b"IHDR");
    b.extend_from_slice(&width.to_be_bytes());
    b.extend_from_slice(&height.to_be_bytes());
    b.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    b
}

/// A JPEG start: SOI, an APP0 segment, then SOF0 with the size.
pub(crate) fn jpeg(width: u16, height: u16) -> Vec<u8> {
    let mut b = vec![0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10];
    b.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
    b.extend_from_slice(&[0xff, 0xc4, 0x00, 0x04, 0x00, 0x00]); // DHT is skipped
    b.extend_from_slice(&[0xff, 0xc0, 0x00, 0x11, 0x08]);
    b.extend_from_slice(&height.to_be_bytes());
    b.extend_from_slice(&width.to_be_bytes());
    b.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1]);
    b
}

#[test]
fn format_comes_from_the_bytes_not_the_name() {
    assert_eq!(detect_format(b"%PDF-1.7\n..."), Some(Format::Pdf));
    // Up to a KB of junk before the header is allowed, as PDF readers allow.
    let mut junk = vec![b' '; 1023];
    junk.extend_from_slice(b"%PDF-1.4");
    assert_eq!(detect_format(&junk), Some(Format::Pdf));
    let mut late = vec![b' '; 1024];
    late.extend_from_slice(b"%PDF-1.4");
    assert_eq!(detect_format(&late), None);
    assert_eq!(detect_format(&png(1, 1)), Some(Format::Png));
    assert_eq!(detect_format(&jpeg(1, 1)), Some(Format::Jpeg));
    assert_eq!(detect_format(&PNG_MAGIC[..7]), None, "a cut-off PNG magic");
    assert_eq!(detect_format(b"GIF89a"), None);
    assert_eq!(detect_format(b"plain text"), None);
    assert_eq!(detect_format(b""), None);
}

#[test]
fn image_sizes_from_png_and_jpeg_headers() {
    assert_eq!(image_size(&png(1600, 900), Format::Png), Some((1600, 900)));
    assert_eq!(image_size(&jpeg(640, 480), Format::Jpeg), Some((640, 480)));
    assert_eq!(image_size(&png(1, 1)[..20], Format::Png), None, "cut short");
    let mut broken = jpeg(640, 480);
    broken[2] = 0x00;
    assert_eq!(image_size(&broken, Format::Jpeg), None);
    assert_eq!(image_size(b"%PDF-", Format::Pdf), None);
}

#[test]
fn text_decoding_follows_local() {
    assert_eq!(decode_text(b"a\r\nb\rc\n").unwrap(), "a\nb\nc\n");
    assert_eq!(
        decode_text("\u{feff}h\u{e9}".as_bytes()).unwrap(),
        "h\u{e9}"
    );
    let le: Vec<u8> = [0xff, 0xfe, b'h', 0, b'i', 0].to_vec();
    assert_eq!(decode_text(&le).unwrap(), "hi");
    let be: Vec<u8> = [0xfe, 0xff, 0, b'h', 0xd8, 0x3d, 0xde, 0x00].to_vec();
    assert_eq!(decode_text(&be).unwrap(), "h\u{1f600}");
    assert_eq!(decode_text(&[0xff, 0xfe, b'h']), None, "half a UTF-16 unit");
    assert_eq!(
        decode_text(&[0xff, 0xfe, 0x00, 0xd8]),
        None,
        "lone surrogate"
    );
    assert_eq!(decode_text(&[0xc3, 0x28]), None, "invalid UTF-8");
    assert_eq!(decode_text(b"bin\0ary"), None, "NUL bytes");
}

#[test]
fn text_is_limited_in_utf16_units() {
    let short = "x".repeat(MAX_ATTACHMENT_TEXT_CHARS);
    assert_eq!(limit_text(short.clone()), (short, false));
    let (cut, truncated) = limit_text("y".repeat(MAX_ATTACHMENT_TEXT_CHARS + 5));
    assert!(truncated);
    assert_eq!(cut.len(), MAX_ATTACHMENT_TEXT_CHARS);
    // An emoji is two units: one that would straddle the limit becomes U+FFFD.
    let edge = format!("{}\u{1f600}", "z".repeat(MAX_ATTACHMENT_TEXT_CHARS - 1));
    let (cut, truncated) = limit_text(edge);
    assert!(truncated);
    assert!(cut.ends_with('\u{fffd}'));
    assert_eq!(js_len(&cut), MAX_ATTACHMENT_TEXT_CHARS);
}

#[test]
fn iso_times_parse_like_date_parse() {
    let t = SystemTime::UNIX_EPOCH + Duration::from_millis(1_796_826_187_250);
    let text = iso_timestamp(t);
    assert_eq!(parse_iso_ms(&text), Some(1_796_826_187_250));
    assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0));
    assert_eq!(
        parse_iso_ms("2000-02-29T12:00:00.001Z"),
        Some(951_825_600_001)
    );
    for bad in [
        "",
        "yesterday",
        "2026-13-01T00:00:00Z",
        "2026-12-09 14:00:00Z",
        "2026-12-09T14:00:00",
    ] {
        assert_eq!(parse_iso_ms(bad), None, "{bad}");
    }
}

fn text_upload(name: &str, text: &str) -> NewUpload {
    NewUpload {
        name: name.to_owned(),
        format: Some(Format::Text),
        bytes: text.as_bytes().to_vec(),
        text: text.to_owned(),
        ..NewUpload::default()
    }
}

#[test]
fn saved_upload_has_locals_layout_and_shape() {
    let dir = TempDir::new();
    let store = UploadStore::open(&dir.0).unwrap();
    let up = store
        .save(NewUpload {
            name: "shot.png".to_owned(),
            format: Some(Format::Png),
            bytes: png(32, 16),
            width: Some(32),
            height: Some(16),
            ..NewUpload::default()
        })
        .unwrap();
    let id = up.id().to_owned();
    assert!(is_upload_id(&id));
    let data = dir.0.join("uploads").join(format!("{id}.png"));
    assert_eq!(fs::read(&data).unwrap(), png(32, 16));
    let meta = fs::read_to_string(dir.0.join("uploads").join(format!("{id}.json"))).unwrap();
    let expected = format!(
        "{{\n  \"version\": 1,\n  \"id\": \"{id}\",\n  \"name\": \"shot.png\",\n  \"kind\": \"image\",\n  \
         \"format\": \"png\",\n  \"mime\": \"image/png\",\n  \"size\": {},\n  \"text\": \"\",\n  \
         \"truncated\": false,\n  \"pages\": null,\n  \"width\": 32,\n  \"height\": 16,\n  \
         \"createdAt\": \"{}\",\n  \"chatId\": null\n}}",
        png(32, 16).len(),
        up.created_at()
    );
    assert_eq!(
        meta, expected,
        "JSON.stringify(meta, null, 2), LOCAL's key order"
    );
    assert_eq!(store.get(&id).unwrap().unwrap(), up);
    assert_eq!(store.read_bytes(&up).unwrap(), png(32, 16));

    let public = JsonValue::Object(up.public_meta()).to_serde_json();
    assert_eq!(
        public,
        serde_json::json!({"id": id, "name": "shot.png", "kind": "image", "mime": "image/png",
            "size": png(32, 16).len(), "pages": null, "chars": 0, "truncated": false,
            "width": 32, "height": 16})
    );
    let public = up.public_meta();
    let keys: Vec<&str> = public.iter().map(|(k, _)| k).collect();
    assert_eq!(
        keys,
        [
            "id",
            "name",
            "kind",
            "mime",
            "size",
            "pages",
            "chars",
            "truncated",
            "width",
            "height"
        ]
    );

    // A PDF keeps its pages and counts characters as JavaScript does.
    let pdf = store
        .save(NewUpload {
            name: "r.pdf".to_owned(),
            format: Some(Format::Pdf),
            bytes: b"%PDF-1.7".to_vec(),
            text: "--- Page 1 ---\n\u{1f600}".to_owned(),
            truncated: true,
            pages: Some(3),
            ..NewUpload::default()
        })
        .unwrap();
    assert!(
        dir.0
            .join("uploads")
            .join(format!("{}.pdf", pdf.id()))
            .exists()
    );
    let meta = pdf.public_meta();
    assert_eq!(meta.get("kind").unwrap().as_str(), Some("pdf"));
    assert_eq!(meta.get("pages").unwrap().as_u64(), Some(3));
    assert_eq!(meta.get("chars").unwrap().as_u64(), Some(17));
    assert_eq!(meta.get("truncated").unwrap().as_bool(), Some(true));
    let txt = store.save(text_upload("a.txt", "hello")).unwrap();
    assert!(
        dir.0
            .join("uploads")
            .join(format!("{}.txt", txt.id()))
            .exists()
    );
}

#[test]
fn lifecycle_pending_sent_and_cleanup() {
    let dir = TempDir::new();
    let store = UploadStore::open(&dir.0).unwrap();
    let a = store.save(text_upload("a.txt", "alpha")).unwrap();
    let b = store.save(text_upload("b.txt", "beta")).unwrap();
    let c = store.save(text_upload("c.txt", "gamma")).unwrap();
    assert_eq!(a.chat_id(), None);

    let chat = "0123456789abcdef01234567";
    let SentMark::Marked(sent) = store.mark_sent(a.id(), chat).unwrap() else {
        panic!("not marked");
    };
    assert_eq!(sent.chat_id(), Some(chat));
    assert_eq!(store.get(a.id()).unwrap().unwrap().chat_id(), Some(chat));
    // Marking again for the same chat is harmless; another chat is refused.
    assert!(matches!(
        store.mark_sent(a.id(), chat).unwrap(),
        SentMark::Marked(_)
    ));
    assert_eq!(
        store.mark_sent(a.id(), "fedcba9876543210fedcba98").unwrap(),
        SentMark::AlreadySent
    );
    assert_eq!(
        store.mark_sent("ffffffffffffffffffffffff", chat).unwrap(),
        SentMark::Missing
    );
    assert_eq!(
        store.mark_sent("../../etc", chat).unwrap(),
        SentMark::Missing
    );
    assert_eq!(store.get("../x").unwrap(), None);

    // A day later, unsent uploads go; sent ones stay. A fresh one stays too.
    let created = parse_iso_ms(b.created_at()).unwrap();
    assert_eq!(
        store.clean_unsent_at(created + UNSENT_MAX_AGE_MS).unwrap(),
        0
    );
    let removed = store
        .clean_unsent_at(created + UNSENT_MAX_AGE_MS + 60_000)
        .unwrap();
    assert_eq!(removed, 2, "b and c were never sent");
    assert_eq!(store.get(b.id()).unwrap(), None);
    assert!(
        !dir.0
            .join("uploads")
            .join(format!("{}.txt", c.id()))
            .exists()
    );
    assert!(store.get(a.id()).unwrap().is_some());

    // Deleting the chat removes its files.
    let d = store.save(text_upload("d.txt", "delta")).unwrap();
    assert_eq!(store.delete_for_chat(chat).unwrap(), 1);
    assert_eq!(store.get(a.id()).unwrap(), None);
    assert!(
        store.get(d.id()).unwrap().is_some(),
        "unsent, other chat: kept"
    );
    assert!(store.delete(d.id()).unwrap());
    assert!(!store.delete(d.id()).unwrap());
    let left: Vec<_> = fs::read_dir(store.dir()).unwrap().collect();
    assert!(left.is_empty(), "no files or temporary files left behind");
}

#[test]
fn damaged_descriptions_are_errors_on_get_and_skipped_in_cleanup() {
    let dir = TempDir::new();
    let store = UploadStore::open(&dir.0).unwrap();
    let id = "abcdefabcdefabcdefabcdef";
    fs::write(store.dir().join(format!("{id}.json")), "{ not json").unwrap();
    assert!(matches!(store.get(id), Err(ChatError::Damaged { .. })));
    assert_eq!(store.clean_unsent_at(i64::MAX / 2).unwrap(), 0);
    assert_eq!(store.delete_all_sent().unwrap(), 0);
}

#[test]
fn a_store_that_was_never_opened_creates_its_folder_on_first_save() {
    let dir = TempDir::new();
    let store = UploadStore::new(dir.0.join("data"));
    assert_eq!(store.clean_unsent().unwrap(), 0);
    assert_eq!(store.total_bytes(), 0);
    let up = store.save(text_upload("n.txt", "new")).unwrap();
    assert!(store.get(up.id()).unwrap().is_some());
    assert!(store.total_bytes() > 3);
}

// ---- import from a LOCAL uploads folder ------------------------------------------------------

/// Every file in `dir` with its bytes and modification time (to prove a folder is untouched).
fn snapshot(dir: &Path) -> Vec<(String, Vec<u8>, SystemTime)> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            let meta = e.metadata().unwrap();
            (
                e.file_name().into_string().unwrap(),
                fs::read(e.path()).unwrap(),
                meta.modified().unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

/// A LOCAL-style description, written as LOCAL writes it (plus a field this app does not know).
fn local_meta(id: &str, format: &str, size: usize, chat: Option<&str>) -> String {
    let chat = chat.map_or("null".to_owned(), |c| format!("\"{c}\""));
    format!(
        "{{\n  \"version\": 1,\n  \"id\": \"{id}\",\n  \"name\": \"notes.txt\",\n  \"kind\": \"text\",\n  \
         \"format\": \"{format}\",\n  \"mime\": \"text/plain\",\n  \"size\": {size},\n  \"text\": \"hi\",\n  \
         \"truncated\": false,\n  \"pages\": null,\n  \"width\": null,\n  \"height\": null,\n  \
         \"createdAt\": \"2026-01-01T00:00:00.000Z\",\n  \"chatId\": {chat},\n  \"fromLocal\": true\n}}"
    )
}

#[test]
fn import_copies_sent_uploads_byte_for_byte_and_never_touches_the_source() {
    let tmp = TempDir::new();
    let source = tmp.0.join("local-uploads");
    fs::create_dir_all(&source).unwrap();
    let chat = "c0c0c0c0c0c0c0c0c0c0c0c0";
    let put = |id: &str, ext: &str, data: &[u8], meta: &str| {
        fs::write(source.join(format!("{id}.{ext}")), data).unwrap();
        fs::write(source.join(format!("{id}.json")), meta).unwrap();
    };
    // Sent text file and image: copied.
    let a = "aaaaaaaaaaaaaaaaaaaaaaaa";
    put(a, "txt", b"hello", &local_meta(a, "text", 5, Some(chat)));
    let b = "bbbbbbbbbbbbbbbbbbbbbbbb";
    let img = png(3, 2);
    put(b, "png", &img, &local_meta(b, "png", img.len(), Some(chat)));
    // Never sent: not copied.
    let c = "cccccccccccccccccccccccc";
    put(c, "txt", b"draft", &local_meta(c, "text", 5, None));
    // Damaged: broken description, missing file, wrong size, id mismatch, unknown format.
    let d = "dddddddddddddddddddddddd";
    fs::write(source.join(format!("{d}.json")), "{not json").unwrap();
    let e = "eeeeeeeeeeeeeeeeeeeeeeee";
    fs::write(
        source.join(format!("{e}.json")),
        local_meta(e, "text", 5, Some(chat)),
    )
    .unwrap();
    let f = "ffffffffffffffffffffffff";
    put(f, "txt", b"four", &local_meta(f, "text", 99, Some(chat)));
    let g = "111111111111111111111111";
    put(
        g,
        "txt",
        b"x",
        &local_meta("222222222222222222222222", "text", 1, Some(chat)),
    );
    let h = "333333333333333333333333";
    put(h, "txt", b"x", &local_meta(h, "exe", 1, Some(chat)));
    // Already here from an earlier import: left alone even though the source differs.
    let existing = "444444444444444444444444";
    put(
        existing,
        "txt",
        b"new",
        &local_meta(existing, "text", 3, Some(chat)),
    );
    // Not uploads at all.
    fs::write(source.join("readme.md"), "x").unwrap();
    fs::write(source.join(format!("{a}.json.1a2b3c4d.tmp")), "half").unwrap();
    let before = snapshot(&source);

    let store = UploadStore::new(tmp.0.join("observatory"));
    fs::create_dir_all(store.dir()).unwrap();
    fs::write(store.dir().join(format!("{existing}.json")), "mine").unwrap();

    // A dry run says exactly what will happen and writes nothing.
    let dry = store.import_dry_run(&source).unwrap();
    assert_eq!(dry.imported, [a, b]);
    assert_eq!(fs::read_dir(store.dir()).unwrap().count(), 1);

    let report = store.import_from(&source).unwrap();
    assert_eq!(report, dry);
    assert_eq!(report.skipped_existing, [existing]);
    assert_eq!(report.skipped_unsent, [c]);
    assert_eq!(report.bytes, 5 + img.len() as u64);
    let damaged: Vec<(&str, &str)> = report
        .skipped_damaged
        .iter()
        .map(|s| (s.file.as_str(), s.reason.as_str()))
        .collect();
    assert_eq!(damaged.len(), 5, "{damaged:?}");
    let reason = |id: &str| damaged.iter().find(|(f, _)| f.starts_with(id)).unwrap().1;
    assert!(reason(g).contains("does not match"));
    assert!(reason(h).contains("no known file type"));
    assert!(reason(d).contains("not valid JSON"));
    assert!(reason(e).contains("missing"));
    assert!(reason(f).contains("description says 99"));
    assert_eq!(
        report.ignored,
        [format!("{a}.json.1a2b3c4d.tmp"), "readme.md".to_owned()]
    );

    // Byte for byte, unknown fields included; the store reads them back.
    for (id, ext) in [(a, "txt"), (b, "png")] {
        for name in [format!("{id}.json"), format!("{id}.{ext}")] {
            assert_eq!(
                fs::read(store.dir().join(&name)).unwrap(),
                fs::read(source.join(&name)).unwrap(),
                "{name}"
            );
        }
    }
    assert_eq!(store.get(a).unwrap().unwrap().chat_id(), Some(chat));
    assert_eq!(
        fs::read(store.dir().join(format!("{existing}.json"))).unwrap(),
        b"mine"
    );
    assert!(!store.dir().join(format!("{c}.json")).exists());
    assert_eq!(
        snapshot(&source),
        before,
        "the source folder must be unchanged"
    );

    // Idempotent: a second import copies nothing.
    let again = store.import_from(&source).unwrap();
    assert!(again.imported.is_empty());
    assert_eq!(again.bytes, 0);
    assert_eq!(again.skipped_existing, [existing, a, b]);
    assert_eq!(snapshot(&source), before);

    let missing = store.import_from(tmp.0.join("nowhere")).unwrap_err();
    assert!(
        missing
            .to_string()
            .starts_with("Could not read the folder to import from")
    );
}
