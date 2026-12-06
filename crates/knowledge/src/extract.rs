//! Reading the text out of an uploaded file.
//!
//! Files come from customers, so every reader is defensive: a Word file's
//! XML is read with a size cap (no zip bombs), the PDF reader runs behind
//! `catch_unwind` (a broken file fails, it never takes the process down), and
//! the text that comes out is capped. Callers still run this off the async
//! runtime and with a time limit.

use std::io::{Cursor, Read as _};
use std::panic;

use quick_xml::events::Event;

/// The most text one document may hold (characters, after reading).
pub const MAX_TEXT_CHARS: usize = 2_000_000;
/// The most a Word file's main XML may grow to when unpacked.
const MAX_DOCX_XML: u64 = 64 * 1024 * 1024;

/// The kinds of file that can be uploaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileType {
    Txt,
    Md,
    Csv,
    Pdf,
    Docx,
}

impl FileType {
    /// Every kind, in the order the Admin Portal lists them.
    pub const ALL: [Self; 5] = [Self::Txt, Self::Md, Self::Csv, Self::Pdf, Self::Docx];

    /// The kind for a file name's extension (any case).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let (_, ext) = name.rsplit_once('.')?;
        Self::from_key(&ext.to_ascii_lowercase())
    }

    /// The kind for its key (`txt`, `md`, `csv`, `pdf`, `docx`).
    #[must_use]
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == key)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Txt => "txt",
            Self::Md => "md",
            Self::Csv => "csv",
            Self::Pdf => "pdf",
            Self::Docx => "docx",
        }
    }

    /// The content type the original is stored and downloaded with.
    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Txt => "text/plain; charset=utf-8",
            Self::Md => "text/markdown; charset=utf-8",
            Self::Csv => "text/csv; charset=utf-8",
            Self::Pdf => "application/pdf",
            Self::Docx => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        }
    }
}

/// Why no text came out. The codes are shown to the customer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ExtractError {
    /// The file has no text (a scanned PDF, an empty file).
    #[error("no_text")]
    NoText,
    /// The file is damaged, protected, or not the kind its name says.
    #[error("unreadable")]
    Unreadable,
    /// More text than one document may hold.
    #[error("too_much_text")]
    TooMuchText,
}

impl ExtractError {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::NoText => "no_text",
            Self::Unreadable => "unreadable",
            Self::TooMuchText => "too_much_text",
        }
    }
}

/// Reads a file's text, tidied: no control characters, at most one blank
/// line in a row.
///
/// # Errors
/// [`ExtractError`].
pub fn extract(kind: FileType, bytes: &[u8]) -> Result<String, ExtractError> {
    let raw = match kind {
        FileType::Txt | FileType::Md | FileType::Csv => plain(bytes)?,
        FileType::Pdf => pdf(bytes)?,
        FileType::Docx => docx(bytes)?,
    };
    let text = tidy(&raw);
    if text.is_empty() {
        return Err(ExtractError::NoText);
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(ExtractError::TooMuchText);
    }
    Ok(text)
}

fn plain(bytes: &[u8]) -> Result<String, ExtractError> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    String::from_utf8(bytes.to_vec()).map_err(|_| ExtractError::Unreadable)
}

fn pdf(bytes: &[u8]) -> Result<String, ExtractError> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(ExtractError::Unreadable);
    }
    // The reader is not hardened against every broken file; contain it.
    match panic::catch_unwind(|| pdf_extract::extract_text_from_mem(bytes)) {
        Ok(Ok(text)) => Ok(text),
        _ => Err(ExtractError::Unreadable),
    }
}

fn docx(bytes: &[u8]) -> Result<String, ExtractError> {
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| ExtractError::Unreadable)?;
    let file = archive
        .by_name("word/document.xml")
        .map_err(|_| ExtractError::Unreadable)?;
    let mut xml = Vec::new();
    file.take(MAX_DOCX_XML + 1)
        .read_to_end(&mut xml)
        .map_err(|_| ExtractError::Unreadable)?;
    if xml.len() as u64 > MAX_DOCX_XML {
        return Err(ExtractError::TooMuchText);
    }
    docx_text(&xml)
}

/// The text of a Word document's `document.xml`: runs of `w:t`, a tab for
/// `w:tab`, a line break for `w:br`, and a paragraph break after `w:p`.
fn docx_text(xml: &[u8]) -> Result<String, ExtractError> {
    let mut reader = quick_xml::Reader::from_reader(xml);
    let mut out = String::new();
    let mut in_text = false;
    let mut buf = Vec::new();
    loop {
        match reader
            .read_event_into(&mut buf)
            .map_err(|_| ExtractError::Unreadable)?
        {
            Event::Start(e) if e.local_name().as_ref() == b"t" => in_text = true,
            Event::End(e) => match e.local_name().as_ref() {
                b"t" => in_text = false,
                b"p" => out.push_str("\n\n"),
                _ => {}
            },
            Event::Empty(e) => match e.local_name().as_ref() {
                b"tab" => out.push('\t'),
                b"br" | b"cr" => out.push('\n'),
                _ => {}
            },
            Event::Text(t) if in_text => {
                out.push_str(&t.decode().map_err(|_| ExtractError::Unreadable)?);
            }
            Event::GeneralRef(r) if in_text => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    out.push(c);
                } else {
                    let name = r.decode().map_err(|_| ExtractError::Unreadable)?;
                    if let Some(s) = quick_xml::escape::resolve_predefined_entity(&name) {
                        out.push_str(s);
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
        buf.clear();
        if out.len() > MAX_TEXT_CHARS * 4 {
            return Err(ExtractError::TooMuchText);
        }
    }
    Ok(out)
}

/// Drops control characters (except tab and newline), trims each line's
/// end, and keeps at most one blank line in a row.
fn tidy(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut blank_run = 0;
    for line in raw.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let line: String = line
            .chars()
            .filter(|c| !c.is_control() || *c == '\t')
            .collect();
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank_run += 1;
            if blank_run == 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            out.push_str(line);
            out.push('\n');
        }
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    #[test]
    fn kinds_come_from_names() {
        assert_eq!(FileType::from_name("Report.PDF"), Some(FileType::Pdf));
        assert_eq!(FileType::from_name("notes.md"), Some(FileType::Md));
        assert_eq!(FileType::from_name("a.tar.docx"), Some(FileType::Docx));
        assert_eq!(FileType::from_name("program.exe"), None);
        assert_eq!(FileType::from_name("README"), None);
    }

    #[test]
    fn plain_text_is_tidied() {
        let text = extract(
            FileType::Txt,
            b"\xEF\xBB\xBFHello\r\n\r\n\r\n\r\nWorld\x07  \n",
        );
        assert_eq!(text, Ok("Hello\n\nWorld".to_owned()));
        assert_eq!(
            extract(FileType::Md, "আমার সোনার বাংলা".as_bytes()),
            Ok("আমার সোনার বাংলা".to_owned())
        );
    }

    #[test]
    fn bad_files_fail_cleanly() {
        assert_eq!(
            extract(FileType::Txt, b"  \n\n "),
            Err(ExtractError::NoText)
        );
        assert_eq!(
            extract(FileType::Txt, b"\xFF\xFE\x00"),
            Err(ExtractError::Unreadable)
        );
        assert_eq!(
            extract(FileType::Pdf, b"not a pdf"),
            Err(ExtractError::Unreadable)
        );
        assert_eq!(
            extract(FileType::Pdf, b"%PDF-1.7\nbroken"),
            Err(ExtractError::Unreadable)
        );
        assert_eq!(
            extract(FileType::Docx, b"PK\x03\x04junk"),
            Err(ExtractError::Unreadable)
        );
    }

    fn docx_with(document: &str) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        let Ok(()) = zip.start_file("word/document.xml", options) else {
            panic!("zip entry");
        };
        let Ok(()) = zip.write_all(document.as_bytes()) else {
            panic!("zip write");
        };
        match zip.finish() {
            Ok(cursor) => cursor.into_inner(),
            Err(e) => panic!("zip finish: {e}"),
        }
    }

    #[test]
    fn word_text_keeps_paragraphs() {
        let doc = docx_with(concat!(
            r#"<?xml version="1.0" encoding="UTF-8"?>"#,
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
            r#"<w:p><w:r><w:t>Refunds &amp; returns</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Within </w:t></w:r><w:r><w:t>30 days.</w:t><w:tab/><w:t>Ask us.</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>ফেরত নীতি</w:t></w:r></w:p>"#,
            r#"</w:body></w:document>"#
        ));
        assert_eq!(
            extract(FileType::Docx, &doc),
            Ok("Refunds & returns\n\nWithin 30 days.\tAsk us.\n\nফেরত নীতি".to_owned())
        );
    }
}
