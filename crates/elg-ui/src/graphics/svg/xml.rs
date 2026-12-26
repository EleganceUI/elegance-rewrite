//! Minimal, bounded, panic-free XML tokenizer for SVG documents.
//!
//! Enforces strict size, depth, element, and attribute caps so untrusted SVG markup cannot
//! exhaust memory or stack space. DOCTYPE declarations are skipped without entity expansion.

use elg_core::Error;

/// Maximum input byte length accepted by the SVG parser (2 MiB).
pub const MAX_SVG_BYTES: usize = 2 * 1024 * 1024;
/// Maximum XML nesting depth.
pub const MAX_NESTING_DEPTH: usize = 64;
/// Maximum number of XML elements in one document.
pub const MAX_ELEMENTS: usize = 8192;
/// Maximum number of attributes on a single element.
pub const MAX_ATTRIBUTES: usize = 128;

/// A single XML element parsed from an SVG document.
#[derive(Debug, Clone)]
pub(crate) struct XmlElement {
    /// Local tag name with any namespace prefix stripped (e.g. `svg:path` -> `path`).
    pub name: String,
    /// Raw attribute `(name, decoded_value)` pairs in source order.
    pub attributes: Vec<(String, String)>,
    /// Child elements in document order.
    pub children: Vec<XmlElement>,
}

impl XmlElement {
    /// Returns the last attribute value matching `name` (case-sensitive), if present.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Parses `input` into the root XML element (skipping XML declarations, comments, and DOCTYPEs).
pub(crate) fn parse_xml(input: &str) -> Result<XmlElement, Error> {
    if input.len() > MAX_SVG_BYTES {
        return Err(Error::usage(format!(
            "Svg: input exceeds maximum size of {MAX_SVG_BYTES} bytes"
        )));
    }

    let stripped = input.strip_prefix('\u{feff}').unwrap_or(input);
    let mut parser = XmlParser {
        src: stripped,
        bytes: stripped.as_bytes(),
        pos: 0,
        elements: 0,
    };

    parser.parse_root()
}

struct XmlParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    elements: usize,
}

impl<'a> XmlParser<'a> {
    fn error(&self, message: &str) -> Error {
        Error::usage(format!("Svg: {message} at byte {}", self.pos))
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn starts_with(&self, needle: &[u8]) -> bool {
        self.bytes[self.pos..].starts_with(needle)
    }

    fn skip_ws(&mut self) {
        while let Some(b) = self.peek() {
            if b.is_ascii_whitespace() {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn parse_root(&mut self) -> Result<XmlElement, Error> {
        loop {
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                return Err(self.error("expected root <svg> element"));
            }
            if self.starts_with(b"<!--") {
                self.skip_comment()?;
            } else if self.starts_with(b"<?") {
                self.skip_processing_instruction()?;
            } else if self.starts_with(b"<!DOCTYPE") || self.starts_with(b"<!doctype") {
                self.skip_doctype()?;
            } else if self.starts_with(b"<![CDATA[") {
                self.skip_cdata()?;
            } else if self.peek() == Some(b'<') {
                return self.parse_element(0);
            } else {
                return Err(self.error("unexpected content before root element"));
            }
        }
    }

    fn skip_comment(&mut self) -> Result<(), Error> {
        self.pos += 4;
        if let Some(rel) = find_bytes(&self.bytes[self.pos..], b"-->") {
            self.pos += rel + 3;
            Ok(())
        } else {
            Err(self.error("unterminated XML comment"))
        }
    }

    fn skip_processing_instruction(&mut self) -> Result<(), Error> {
        self.pos += 2;
        if let Some(rel) = find_bytes(&self.bytes[self.pos..], b"?>") {
            self.pos += rel + 2;
            Ok(())
        } else {
            Err(self.error("unterminated processing instruction"))
        }
    }

    fn skip_cdata(&mut self) -> Result<(), Error> {
        self.pos += 9;
        if let Some(rel) = find_bytes(&self.bytes[self.pos..], b"]]>") {
            self.pos += rel + 3;
            Ok(())
        } else {
            Err(self.error("unterminated CDATA section"))
        }
    }

    fn skip_doctype(&mut self) -> Result<(), Error> {
        self.pos += 2;
        let mut depth = 1_usize;
        let mut quote: Option<u8> = None;

        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;

            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
                continue;
            }

            match b {
                b'"' | b'\'' => quote = Some(b),
                b'<' => depth = depth.saturating_add(1),
                b'>' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(());
                    }
                }
                _ => {}
            }
        }

        Err(self.error("unterminated DOCTYPE"))
    }

    fn parse_element(&mut self, depth: usize) -> Result<XmlElement, Error> {
        if depth > MAX_NESTING_DEPTH {
            return Err(self.error("exceeded maximum nesting depth"));
        }

        self.elements += 1;
        if self.elements > MAX_ELEMENTS {
            return Err(self.error("exceeded maximum element count"));
        }

        if self.peek() != Some(b'<') {
            return Err(self.error("expected '<'"));
        }
        self.pos += 1;

        let raw_name = self.read_name()?;
        let name = strip_namespace(raw_name).to_owned();
        let mut attributes = Vec::new();
        let self_closing;

        loop {
            self.skip_ws();
            if self.starts_with(b"/>") {
                self.pos += 2;
                self_closing = true;
                break;
            }
            if self.peek() == Some(b'>') {
                self.pos += 1;
                self_closing = false;
                break;
            }
            if self.pos >= self.bytes.len() {
                return Err(self.error("unexpected end of input inside start tag"));
            }
            if attributes.len() >= MAX_ATTRIBUTES {
                return Err(self.error("exceeded maximum attribute count"));
            }

            let attr_name = self.read_name()?;
            self.skip_ws();
            if self.peek() != Some(b'=') {
                return Err(self.error("expected '=' after attribute name"));
            }
            self.pos += 1;
            self.skip_ws();
            let value = self.read_attr_value()?;
            attributes.push((attr_name.to_owned(), value));
        }

        let mut children = Vec::new();
        if self_closing {
            return Ok(XmlElement {
                name,
                attributes,
                children,
            });
        }

        loop {
            self.skip_text();
            if self.pos >= self.bytes.len() {
                return Err(self.error("unexpected end of input before closing tag"));
            }
            if self.starts_with(b"</") {
                self.pos += 2;
                let close_raw = self.read_name()?;
                let close_name = strip_namespace(close_raw);
                self.skip_ws();
                if self.peek() != Some(b'>') {
                    return Err(self.error("expected '>' after closing tag name"));
                }
                self.pos += 1;
                if close_name != name {
                    return Err(self.error("mismatched closing tag"));
                }
                break;
            }
            if self.starts_with(b"<!--") {
                self.skip_comment()?;
            } else if self.starts_with(b"<?") {
                self.skip_processing_instruction()?;
            } else if self.starts_with(b"<![CDATA[") {
                self.skip_cdata()?;
            } else if self.starts_with(b"<!") {
                self.skip_doctype()?;
            } else if self.peek() == Some(b'<') {
                let child = self.parse_element(depth + 1)?;
                children.push(child);
            } else {
                self.pos += 1;
            }
        }

        Ok(XmlElement {
            name,
            attributes,
            children,
        })
    }

    fn skip_text(&mut self) {
        while let Some(b) = self.peek() {
            if b == b'<' {
                break;
            }
            self.pos += 1;
        }
    }

    fn read_name(&mut self) -> Result<&'a str, Error> {
        let start = self.pos;
        while let Some(b) = self.peek() {
            if is_name_byte(b) {
                self.pos += 1;
            } else {
                break;
            }
        }
        if self.pos == start {
            return Err(self.error("expected XML identifier"));
        }
        Ok(&self.src[start..self.pos])
    }

    fn read_attr_value(&mut self) -> Result<String, Error> {
        let Some(quote) = self.peek().filter(|b| *b == b'"' || *b == b'\'') else {
            return Err(self.error("expected quoted attribute value"));
        };
        self.pos += 1;
        let start = self.pos;

        while let Some(b) = self.peek() {
            if b == quote {
                let raw = &self.src[start..self.pos];
                self.pos += 1;
                return Ok(decode_entities(raw));
            }
            self.pos += 1;
        }

        Err(self.error("unterminated attribute value"))
    }
}

fn strip_namespace(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.')
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn decode_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }

    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;

    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];

        if let Some(semi) = rest.find(';') {
            let entity = &rest[..semi];
            let decoded = match entity {
                "lt" => Some('<'),
                "gt" => Some('>'),
                "amp" => Some('&'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => {
                    entity[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };

            if let Some(ch) = decoded {
                out.push(ch);
                rest = &rest[semi + 1..];
                continue;
            }
        }

        out.push('&');
    }

    out.push_str(rest);
    out
}
