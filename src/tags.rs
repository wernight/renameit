//! Read and edit the tags of MP3 files (ID3).

use id3::frame::Comment;
use id3::{Tag, TagLike, Version};

/// The editable fields, in display order.
pub const FIELDS: [&str; 8] = ["Title", "Artist", "Album", "Album artist", "Year", "Track", "Genre", "Comment"];
pub const TITLE: usize = 0;
pub const ARTIST: usize = 1;
pub const ALBUM: usize = 2;
pub const ALBUM_ARTIST: usize = 3;
pub const YEAR: usize = 4;
pub const TRACK: usize = 5;
pub const GENRE: usize = 6;
pub const COMMENT: usize = 7;

/// The value of each field ([`FIELDS`]); empty when missing.
pub type Values = [String; 8];

/// Whether the tags of this file can be edited.
pub fn is_mp3(path: &str) -> bool {
    path.len() >= 4 && path.as_bytes()[path.len() - 4..].eq_ignore_ascii_case(b".mp3")
}

fn read_tag(path: &str) -> Result<Option<Tag>, String> {
    // ID3v2, or else ID3v1 (converted).
    id3::no_tag_ok(id3::v1v2::read_from_path(path)).map_err(|e| e.to_string())
}

/// Read the tags of a file (all empty when it has none).
pub fn read(path: &str) -> Result<Values, String> {
    let Some(tag) = read_tag(path)? else { return Ok(Values::default()) };
    let text = |id: &str| tag.get(id).and_then(|f| f.content().text()).map(|s| s.replace('\0', "; ")).unwrap_or_default();
    let mut year = text("TYER");
    if year.is_empty() {
        year = text("TDRC");
    }
    let mut v = Values::default();
    v[TITLE] = text("TIT2");
    v[ARTIST] = text("TPE1");
    v[ALBUM] = text("TALB");
    v[ALBUM_ARTIST] = text("TPE2");
    v[YEAR] = year;
    v[TRACK] = text("TRCK");
    v[GENRE] = tag.genre_parsed().map(|g| g.to_string()).unwrap_or_default();
    v[COMMENT] = tag.comments().next().map(|c| c.text.clone()).unwrap_or_default();
    Ok(v)
}

/// Change some fields of a file (`(field, value)`, an empty value removes
/// the field). The other fields and the modification time are kept.
pub fn write(path: &str, changes: &[(usize, String)]) -> Result<(), String> {
    let mut tag = read_tag(path)?.unwrap_or_default();
    // Keep ID3v2.4 tags as they are; else v2.3, read by most players.
    let version = if tag.version() == Version::Id3v24 { Version::Id3v24 } else { Version::Id3v23 };
    for (field, value) in changes {
        let value = value.trim();
        let id = match *field {
            TITLE => "TIT2",
            ARTIST => "TPE1",
            ALBUM => "TALB",
            ALBUM_ARTIST => "TPE2",
            TRACK => "TRCK",
            GENRE => "TCON",
            YEAR => {
                tag.remove("TYER");
                tag.remove("TDRC");
                if !value.is_empty() {
                    tag.set_text(if version == Version::Id3v24 { "TDRC" } else { "TYER" }, value);
                }
                continue;
            }
            COMMENT => {
                tag.remove_comment(None, None);
                if !value.is_empty() {
                    tag.add_frame(Comment { lang: "eng".into(), description: String::new(), text: value.into() });
                }
                continue;
            }
            _ => continue,
        };
        if value.is_empty() {
            tag.remove(id);
        } else {
            tag.set_text(id, value);
        }
    }
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    id3::v1v2::write_to_path(path, &tag, version).map_err(|e| e.to_string())?;
    if let Some(t) = modified {
        let _ = std::fs::File::options().write(true).open(path).and_then(|f| f.set_modified(t));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_and_read_back() {
        let d = std::env::temp_dir().join(format!("renameit-tags-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("song.mp3");
        std::fs::write(&f, [0xFFu8, 0xFB, 0x90, 0x00, 0, 0, 0, 0]).unwrap();
        let p = f.to_string_lossy().to_string();
        let before = std::fs::metadata(&f).unwrap().modified().unwrap();

        // No tag yet.
        assert_eq!(read(&p).unwrap(), Values::default());

        let changes: Vec<(usize, String)> = vec![
            (TITLE, "Täst".into()),
            (ARTIST, "Artist".into()),
            (ALBUM, "Album".into()),
            (YEAR, "1999".into()),
            (TRACK, "3/12".into()),
            (GENRE, "Rock".into()),
            (COMMENT, "Nice".into()),
        ];
        write(&p, &changes).unwrap();
        let v = read(&p).unwrap();
        assert_eq!(
            (v[TITLE].as_str(), v[ARTIST].as_str(), v[ALBUM].as_str(), v[YEAR].as_str()),
            ("Täst", "Artist", "Album", "1999")
        );
        assert_eq!((v[TRACK].as_str(), v[GENRE].as_str(), v[COMMENT].as_str()), ("3/12", "Rock", "Nice"));
        assert_eq!(v[ALBUM_ARTIST], "");

        // Only the changed fields; an empty value removes the field.
        write(&p, &[(ARTIST, "Other".into()), (COMMENT, String::new())]).unwrap();
        let v = read(&p).unwrap();
        assert_eq!((v[TITLE].as_str(), v[ARTIST].as_str(), v[COMMENT].as_str()), ("Täst", "Other", ""));
        // The audio data and the modification time are kept.
        assert!(std::fs::read(&f).unwrap().ends_with(&[0xFF, 0xFB, 0x90, 0x00, 0, 0, 0, 0]));
        assert_eq!(std::fs::metadata(&f).unwrap().modified().unwrap(), before);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn mp3_extension() {
        assert!(is_mp3("/a/b.MP3"));
        assert!(!is_mp3("/a/b.mp3.txt"));
    }
}
