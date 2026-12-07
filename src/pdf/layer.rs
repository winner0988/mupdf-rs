//! Showing and hiding layers the way a reader's layer panel does: the entries of the current
//! optional content configuration's UI ([`pdf_count_layer_config_ui`],
//! [`pdf_layer_config_ui_info`], [`pdf_toggle_layer_config_ui`]), for
//! winner0988/Pdf-reader#442.
//!
//! The list is MuPDF's reading of the configuration's `/Order`, `/RBGroups` and `/Locked`
//! (`pdf-layer.c`, `load_ui`): labels, check boxes and radio buttons, each with its depth in
//! the tree. Toggling an entry changes only MuPDF's in-memory state for the open document,
//! which rendering reads (`pdf_is_ocg_hidden`); the file is not changed, so saving writes the
//! layers as the file had them. MuPDF keeps radio groups and locked entries itself: toggling
//! a radio button turns the rest of its group off, and toggling a locked entry or a label does
//! nothing.
//!
//! The glue (`mupdf-sys/wrapper/pdf_document.c`) checks the index against
//! [`pdf_count_layer_config_ui`] inside `fz_try`, before MuPDF looks it up, and the Rust side
//! checks it again, so a bad index is an error and never reaches MuPDF's array.
//!
//! [`pdf_count_layer_config_ui`]: mupdf_sys::pdf_count_layer_config_ui
//! [`pdf_layer_config_ui_info`]: mupdf_sys::pdf_layer_config_ui_info
//! [`pdf_toggle_layer_config_ui`]: mupdf_sys::pdf_toggle_layer_config_ui

use std::ffi::{c_int, CStr};

use mupdf_sys::*;

use crate::pdf::PdfDocument;
use crate::{context, from_enum, Error};

from_enum! { pdf_layer_config_ui_type => pdf_layer_config_ui_type,
    /// The kind of an entry in a layer configuration's UI (`pdf_layer_config_ui_type`).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub enum LayerConfigUiType {
        /// A heading from a string in `/Order`; it cannot be toggled.
        Label = PDF_LAYER_UI_LABEL,
        /// A layer that turns on and off by itself.
        Checkbox = PDF_LAYER_UI_CHECKBOX,
        /// A layer in one of the configuration's `/RBGroups`: turning it on turns the others
        /// in its group off.
        Radiobox = PDF_LAYER_UI_RADIOBOX,
    }
}

/// One entry of the current layer configuration's UI, copied out of MuPDF's
/// `pdf_layer_config_ui`, so it stays valid whatever happens to the document afterwards.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct LayerConfigUiEntry {
    /// The layer's `/Name`, or the label's text; empty when the file gives none.
    pub text: String,
    /// The depth in the tree that `/Order` describes; top-level entries are 0.
    pub depth: u32,
    /// MuPDF's `type`: label, check box or radio button.
    pub kind: LayerConfigUiType,
    /// Whether the layer is shown now (always `false` for a label).
    pub selected: bool,
    /// Whether the layer is in the configuration's `/Locked` array (always `true` for a
    /// label): toggling it does nothing.
    pub locked: bool,
}

impl PdfDocument {
    /// The number of entries in the current layer configuration's UI
    /// (`pdf_count_layer_config_ui`): 0 when the document has no optional content, or its
    /// configuration has no `/Order`.
    pub fn count_layer_config_ui(&self) -> Result<usize, Error> {
        let count = unsafe { ffi_try!(mupdf_pdf_count_layer_config_ui(context(), self.as_raw())) }?;
        // MuPDF never returns a negative count; treat one as no entries rather than trust it.
        Ok(usize::try_from(count).unwrap_or(0))
    }

    /// Entry `ui` of the current layer configuration's UI (`pdf_layer_config_ui_info`).
    ///
    /// Returns [`Error::InvalidArgument`] when `ui` is not below
    /// [`count_layer_config_ui`](Self::count_layer_config_ui).
    pub fn layer_config_ui_info(&self, ui: usize) -> Result<LayerConfigUiEntry, Error> {
        let index = self.checked_layer_config_ui_index(ui)?;
        let mut info = pdf_layer_config_ui {
            text: std::ptr::null(),
            depth: 0,
            type_: PDF_LAYER_UI_LABEL,
            selected: 0,
            locked: 0,
        };
        unsafe {
            ffi_try!(mupdf_pdf_layer_config_ui_info(
                context(),
                self.as_raw(),
                index,
                &raw mut info
            ))
        }?;
        // `info.text` points into the document's objects (the layer's `/Name` or the label's
        // string): copy it now, before anything else can change the document.
        let text = if info.text.is_null() {
            String::new()
        } else {
            unsafe { CStr::from_ptr(info.text) }
                .to_string_lossy()
                .into_owned()
        };
        Ok(LayerConfigUiEntry {
            text,
            // MuPDF makes top-level entries depth 0 (`populate_ui`), so a negative depth
            // cannot happen; treat one as the top level.
            depth: u32::try_from(info.depth).unwrap_or(0),
            // MuPDF only stores the three kinds; anything else cannot be toggled either.
            kind: LayerConfigUiType::try_from(info.type_).unwrap_or(LayerConfigUiType::Label),
            selected: info.selected != 0,
            locked: info.locked != 0,
        })
    }

    /// Toggles entry `ui` of the current layer configuration's UI
    /// (`pdf_toggle_layer_config_ui`).
    ///
    /// Only MuPDF's in-memory state changes; the file does not. Toggling a radio button on
    /// turns the rest of its group off; toggling a label or a locked entry does nothing.
    /// Returns [`Error::InvalidArgument`] when `ui` is not below
    /// [`count_layer_config_ui`](Self::count_layer_config_ui).
    pub fn toggle_layer_config_ui(&mut self, ui: usize) -> Result<(), Error> {
        let index = self.checked_layer_config_ui_index(ui)?;
        unsafe {
            ffi_try!(mupdf_pdf_toggle_layer_config_ui(
                context(),
                self.as_raw(),
                index
            ))
        }
    }

    fn checked_layer_config_ui_index(&self, ui: usize) -> Result<c_int, Error> {
        let count = self.count_layer_config_ui()?;
        if ui >= count {
            return Err(Error::InvalidArgument(format!(
                "layer config UI entry {ui} is out of range (the configuration has {count})"
            )));
        }
        Ok(c_int::try_from(ui)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The glue's own check, whatever the Rust side checks first: an index out of range
    /// is refused before MuPDF looks it up (MuPDF's own message is different).
    #[test]
    fn the_glue_refuses_an_index_out_of_range() {
        let mut doc = PdfDocument::new();
        doc.add_optional_content_group("Only layer").unwrap();
        assert_eq!(doc.count_layer_config_ui().unwrap(), 1);

        for ui in [-1, 1, c_int::MAX, c_int::MIN] {
            let mut info = pdf_layer_config_ui {
                text: std::ptr::null(),
                depth: 0,
                type_: PDF_LAYER_UI_LABEL,
                selected: 0,
                locked: 0,
            };
            let info_result = unsafe {
                ffi_try!(mupdf_pdf_layer_config_ui_info(
                    context(),
                    doc.as_raw(),
                    ui,
                    &raw mut info
                ))
            };
            let toggle_result = unsafe {
                ffi_try!(mupdf_pdf_toggle_layer_config_ui(
                    context(),
                    doc.as_raw(),
                    ui
                ))
            };
            for result in [info_result, toggle_result] {
                match result {
                    Err(Error::MuPdf(error)) => {
                        assert_eq!(error.code, FZ_ERROR_ARGUMENT as i32);
                        assert!(
                            error.message.contains("layer config UI entry"),
                            "{}",
                            error.message
                        );
                    }
                    other => panic!("index {ui}: expected the glue's error, got {other:?}"),
                }
            }
            assert!(info.text.is_null());
        }

        // Index 0 is in range, and nothing above changed it.
        let entry = doc.layer_config_ui_info(0).unwrap();
        assert_eq!(entry.text, "Only layer");
        assert!(entry.selected);
    }
}
