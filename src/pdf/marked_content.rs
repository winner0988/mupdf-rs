//! Alternate text in the inline property lists of marked content, for
//! winner0988/Pdf-reader#803 (ADR 0038 there).
//!
//! A content stream can carry a marked-content property list inline, as the operand of `BDC` or
//! `DP`: `/Span <</MCID 0 /ActualText (...)>> BDC`. Its `/ActualText`, `/Alt` and `/E` are text
//! that a redaction must not leave behind. [`PdfRedactOptions::remove_marked_content_alt_text`]
//! removes them while redacting (a patch of MuPDF in `mupdf-sys/build.rs`);
//! [`PdfPage::inline_marked_content_alt_text`] reads them without changing anything, to check
//! what is left.
//!
//! Both cover the same content: the page's content streams and the Form XObjects drawn from
//! them, at any depth. Patterns, soft masks, Type 3 glyphs and annotation appearances are not
//! covered, as MuPDF's redaction does not rewrite them. Named property lists
//! (`/Span /MC0 BDC`, the dictionary in `/Resources /Properties`) are not covered either: they
//! are objects a caller can walk and change itself.
//!
//! [`PdfRedactOptions::remove_marked_content_alt_text`]: crate::pdf::PdfRedactOptions::remove_marked_content_alt_text

use std::ffi::c_int;

use mupdf_sys::*;

use crate::pdf::{PdfObject, PdfPage};
use crate::{context, Error, FFIWrapper};

/// The key of an inline property list that held alternate text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MarkedContentAltTextKey {
    /// `/ActualText`: replacement text for the marked content.
    ActualText,
    /// `/Alt`: alternate description.
    Alt,
    /// `/E`: expansion of an abbreviation.
    E,
}

impl MarkedContentAltTextKey {
    /// The key's PDF name, without the slash.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ActualText => "ActualText",
            Self::Alt => "Alt",
            Self::E => "E",
        }
    }

    fn from_name(name: &[u8]) -> Option<Self> {
        match name {
            b"ActualText" => Some(Self::ActualText),
            b"Alt" => Some(Self::Alt),
            b"E" => Some(Self::E),
            _ => None,
        }
    }
}

/// One `/ActualText`, `/Alt` or `/E` found in an inline property list of `BDC` or `DP`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineMarkedContentAltText {
    pub key: MarkedContentAltTextKey,
    /// The value as a PDF text string, or `None` when the value is not a string (the key is
    /// there all the same).
    pub text: Option<String>,
    /// 0 for the page's own content, 1 for a Form XObject the page draws, 2 for one that form
    /// draws, and so on.
    pub form_depth: u32,
}

/// Bounds on [`PdfPage::inline_marked_content_alt_text`]. Going past one is an error
/// (`FZ_ERROR_LIMIT`), never a shorter list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MarkedContentAltTextLimits {
    /// How deep Form XObjects may be nested; 0 reads the page's own content only and refuses
    /// any form it draws.
    pub max_form_depth: u32,
    /// How many times in all a Form XObject may be entered (a form drawn twice counts twice).
    pub max_forms: u32,
    /// How many findings may be returned.
    pub max_entries: u32,
}

impl Default for MarkedContentAltTextLimits {
    fn default() -> Self {
        Self {
            max_form_depth: 32,
            max_forms: 10_000,
            max_entries: 100_000,
        }
    }
}

/// What [`PdfPage::inline_marked_content_alt_text`] found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InlineMarkedContentAltTextScan {
    /// In content order, a form's findings where the form is drawn.
    pub entries: Vec<InlineMarkedContentAltText>,
    /// Syntax errors MuPDF's interpreter skipped while reading. After 100 in one content stream it
    /// stops reading that stream, so a caller that must see everything should not trust a scan
    /// with errors.
    pub content_errors: u32,
}

fn limit_to_c_int(value: u32, what: &str) -> Result<c_int, Error> {
    c_int::try_from(value).map_err(|_| {
        Error::InvalidArgument(format!("{what} {value} is larger than {}", c_int::MAX))
    })
}

impl PdfPage {
    /// Reads the `/ActualText`, `/Alt` and `/E` of the inline property lists of `BDC` and `DP` in
    /// this page's content and in the Form XObjects it draws, without changing the document.
    /// Named property lists are not reported. A form that draws itself, directly or through
    /// others, is read once on the way in.
    pub fn inline_marked_content_alt_text(
        &self,
        limits: MarkedContentAltTextLimits,
    ) -> Result<InlineMarkedContentAltTextScan, Error> {
        let max_depth = limit_to_c_int(limits.max_form_depth, "max_form_depth")?;
        let max_forms = limit_to_c_int(limits.max_forms, "max_forms")?;
        let max_entries = limit_to_c_int(limits.max_entries, "max_entries")?;
        let mut content_errors: c_int = 0;
        let found = unsafe {
            ffi_try!(mupdf_pdf_page_inline_marked_content_alt_text(
                context(),
                self.as_ptr().cast_mut(),
                max_depth,
                max_forms,
                max_entries,
                &mut content_errors
            ))
        }?;
        if found.is_null() {
            return Err(Error::UnexpectedNullPtr);
        }
        let found = unsafe { PdfObject::from_raw(found) };

        let mut entries = Vec::with_capacity(found.len()?);
        for entry in found.array_iter()? {
            let entry = entry?;
            let key = entry
                .get_array(0)?
                .map(|key| key.as_name())
                .transpose()?
                .as_deref()
                .and_then(MarkedContentAltTextKey::from_name)
                .ok_or(Error::UnexpectedNullPtr)?;
            let text = match entry.get_array(1)? {
                Some(value) if value.is_string()? => Some(value.as_string()?),
                _ => None,
            };
            let form_depth = entry
                .get_array(2)?
                .map(|depth| depth.as_int())
                .transpose()?
                .and_then(|depth| u32::try_from(depth).ok())
                .ok_or(Error::UnexpectedNullPtr)?;
            entries.push(InlineMarkedContentAltText {
                key,
                text,
                form_depth,
            });
        }
        Ok(InlineMarkedContentAltTextScan {
            entries,
            content_errors: u32::try_from(content_errors).unwrap_or(u32::MAX),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::c_int;

    use mupdf_sys::*;

    use crate::pdf::PdfDocument;
    use crate::{context, Error, FFIWrapper, Size};

    use super::MarkedContentAltTextLimits;

    /// The glue itself refuses negative limits, not only the `u32` conversion in Rust.
    #[test]
    fn the_glue_refuses_negative_limits() {
        let mut doc = PdfDocument::new();
        let page = doc.new_page(Size::A4).unwrap();
        for (depth, forms, entries) in [(-1, 1, 1), (1, -1, 1), (1, 1, -1), (c_int::MIN, 0, 0)] {
            let mut errors: c_int = -7;
            let result = unsafe {
                ffi_try!(mupdf_pdf_page_inline_marked_content_alt_text(
                    context(),
                    page.as_ptr().cast_mut(),
                    depth,
                    forms,
                    entries,
                    &mut errors
                ))
            };
            match result {
                Err(Error::MuPdf(error)) => {
                    assert_eq!(error.code, FZ_ERROR_ARGUMENT as i32);
                    assert!(
                        error.message.contains("must not be negative"),
                        "{}",
                        error.message
                    );
                }
                other => panic!(
                    "({depth}, {forms}, {entries}): expected the glue's error, got {other:?}"
                ),
            }
            assert_eq!(errors, 0, "the error count is reset before anything else");
        }
    }

    #[test]
    fn limits_past_c_int_are_refused_in_rust() {
        let mut doc = PdfDocument::new();
        let page = doc.new_page(Size::A4).unwrap();
        let too_big = c_int::MAX as u32 + 1;
        for limits in [
            MarkedContentAltTextLimits {
                max_form_depth: too_big,
                ..Default::default()
            },
            MarkedContentAltTextLimits {
                max_forms: too_big,
                ..Default::default()
            },
            MarkedContentAltTextLimits {
                max_entries: too_big,
                ..Default::default()
            },
        ] {
            match page.inline_marked_content_alt_text(limits) {
                Err(Error::InvalidArgument(message)) => assert!(message.contains("larger than")),
                other => panic!("expected InvalidArgument, got {other:?}"),
            }
        }
    }
}
