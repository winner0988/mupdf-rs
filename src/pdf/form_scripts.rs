//! Safe wrappers for PDF form field JavaScript events and document events
//! ([`pdf_field_event_keystroke`], [`pdf_field_event_format`], [`pdf_field_event_validate`],
//! [`pdf_field_event_calculate`], and [`pdf_set_doc_event_callback`]), for
//! winner0988/Pdf-reader#907 and #238 (ADR 0021).
//!
//! All MuPDF calls run inside `fz_try` in `mupdf-sys/wrapper/pdf_form_scripts.c`, and all
//! returned strings are copied out of MuPDF's allocator before returning so no pointer into
//! MuPDF memory escapes.
//!
//! Document-event callbacks receive only a fixed [`PdfDocEvent`] enum (never raw URLs,
//! alert messages, email parameters or menu names) and take no external action. Panics in the
//! Rust callback are caught with [`std::panic::catch_unwind`] and converted to
//! `FZ_ERROR_ABORT` on the C side, so `longjmp` never crosses a Rust frame.
//!
//! Note on MuPDF's `pdf_js_execute`: when a field script has a JS syntax error, throws a JS
//! exception, or hits mujs's runtime instruction limit (`PDF_JS_LIMIT_RUNTIME`), MuPDF's
//! `pdf_field_event_*` catches the JS error inside mujs rather than throwing a Fitz error;
//! the calls finish cleanly without crashing and leave the field unchanged. Invalid or
//! deleted field objects, cross-document objects, MuPDF internal errors, and panicking
//! document-event callbacks return `Err(Error::MuPdf(_))`.
//!
//! When built without the `js` Cargo feature (`FZ_ENABLE_JS=0`), all methods still compile
//! and validate the field object, returning no-op / empty results without executing scripts.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::panic::{self, AssertUnwindSafe};

use mupdf_sys::*;

use crate::pdf::{PdfDocument, PdfObject};
use crate::{context, Error};

/// A document-level action requested by a PDF script (`pdf_doc_event` in `event.h`).
///
/// The callback receives only this fixed enum and MuPDF performs no external action for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PdfDocEvent {
    /// `app.alert(...)` (`PDF_DOCUMENT_EVENT_ALERT`).
    Alert,
    /// `this.print(...)` (`PDF_DOCUMENT_EVENT_PRINT`).
    Print,
    /// `app.launchURL(...)` (`PDF_DOCUMENT_EVENT_LAUNCH_URL`).
    LaunchUrl,
    /// `this.mailDoc(...)` (`PDF_DOCUMENT_EVENT_MAIL_DOC`).
    MailDoc,
    /// Form submission (`PDF_DOCUMENT_EVENT_SUBMIT`).
    Submit,
    /// `app.execMenuItem(...)` (`PDF_DOCUMENT_EVENT_EXEC_MENU_ITEM`).
    ExecMenuItem,
}

impl PdfDocEvent {
    fn from_raw(kind: mupdf_pdf_doc_event_kind) -> Option<Self> {
        Some(match kind {
            MUPDF_PDF_DOC_EVENT_ALERT => Self::Alert,
            MUPDF_PDF_DOC_EVENT_PRINT => Self::Print,
            MUPDF_PDF_DOC_EVENT_LAUNCH_URL => Self::LaunchUrl,
            MUPDF_PDF_DOC_EVENT_MAIL_DOC => Self::MailDoc,
            MUPDF_PDF_DOC_EVENT_SUBMIT => Self::Submit,
            MUPDF_PDF_DOC_EVENT_EXEC_MENU_ITEM => Self::ExecMenuItem,
            _ => return None,
        })
    }
}

/// Input to [`PdfDocument::field_event_keystroke`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeystrokeEvent<'a> {
    /// The field's value before the keystroke (or the candidate value when `will_commit` is true).
    pub value: &'a str,
    /// The text being inserted by the keystroke (empty when deleting or committing).
    pub change: &'a str,
    /// Start of the selection range in `value` (or `-1` when committing).
    pub sel_start: i32,
    /// End of the selection range in `value` (or `-1` when committing).
    pub sel_end: i32,
    /// Whether the edit is being committed rather than an in-progress keystroke.
    pub will_commit: bool,
}

/// Owned result of [`PdfDocument::field_event_keystroke`].
///
/// All strings are copied out of MuPDF before returning; no pointers into MuPDF memory remain.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeystrokeEventResult {
    /// Whether the script accepted the keystroke (`event.rc`).
    pub accepted: bool,
    /// The (possibly script-modified) inserted text (`event.change`), or `None` when rejected.
    pub new_change: Option<String>,
    /// The (possibly script-modified) field value (`event.value`), or `None` when rejected.
    pub new_value: Option<String>,
    /// Selection start after the script ran (`event.selStart`).
    pub sel_start: i32,
    /// Selection end after the script ran (`event.selEnd`).
    pub sel_end: i32,
}

/// Owned result of [`PdfDocument::field_event_validate`].
///
/// Any replacement value is copied out of MuPDF before returning; no pointers into MuPDF
/// memory remain.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ValidateEventResult {
    /// Whether the script accepted the value (`event.rc`).
    pub accepted: bool,
    /// The (possibly script-modified) value when a validation script ran and accepted it;
    /// `None` when rejected, when the field has no validation script, or when JS is disabled.
    pub new_value: Option<String>,
}

/// RAII guard for a `malloc`-allocated C string returned by `mupdf-sys/wrapper/pdf_form_scripts.c`.
struct OwnedCString(*mut c_char);

impl OwnedCString {
    fn to_option_string(&self) -> Option<String> {
        if self.0.is_null() {
            return None;
        }
        // SAFETY: non-null pointers from `pdf_form_scripts.c` are valid NUL-terminated
        // `malloc`-allocated C strings owned exclusively by this guard.
        let s = unsafe { CStr::from_ptr(self.0) }
            .to_string_lossy()
            .into_owned();
        Some(s)
    }
}

impl Drop for OwnedCString {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: allocated with `malloc` in `pdf_form_scripts.c` and freed once here.
            unsafe { mupdf_drop_str(self.0) };
            self.0 = std::ptr::null_mut();
        }
    }
}

struct DocEventHandlerState {
    handler: Box<dyn FnMut(PdfDocEvent)>,
    panicked: bool,
}

/// C-callable trampoline for `mupdf_pdf_set_doc_event_handler`.
///
/// Returns 0 on normal completion, or -1 if the Rust callback panicked; the C glue then
/// records the panic and throws `FZ_ERROR_ABORT`, so `longjmp` never crosses a Rust frame.
///
/// # Safety
///
/// `opaque` must be a valid pointer produced by `Box::into_raw` for [`DocEventHandlerState`]
/// and must not be aliased during the call.
unsafe extern "C" fn doc_event_callback(
    opaque: *mut c_void,
    kind: mupdf_pdf_doc_event_kind,
) -> c_int {
    if opaque.is_null() {
        return 0;
    }
    // SAFETY: `opaque` is owned by the document's `event_cb_data` and only accessed while
    // `PdfDocument` is mutably borrowed (single-threaded, no aliasing).
    let state = unsafe { &mut *opaque.cast::<DocEventHandlerState>() };
    if state.panicked {
        return -1;
    }
    let Some(event) = PdfDocEvent::from_raw(kind) else {
        return 0;
    };
    let handler = &mut state.handler;
    match panic::catch_unwind(AssertUnwindSafe(|| handler(event))) {
        Ok(()) => 0,
        Err(payload) => {
            state.panicked = true;
            // Dropping the panic payload runs its destructor, which could also panic.
            let _ = panic::catch_unwind(AssertUnwindSafe(move || drop(payload)));
            -1
        }
    }
}

/// C-callable destructor for [`DocEventHandlerState`] registered with MuPDF.
///
/// # Safety
///
/// `opaque` must be either null or a pointer previously returned by `Box::into_raw` for
/// [`DocEventHandlerState`], and must be freed at most once.
unsafe extern "C" fn drop_doc_event_handler(opaque: *mut c_void) {
    if opaque.is_null() {
        return;
    }
    // Catch any panic from the closure's Drop impl so unwinding never crosses into C.
    let _ = panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `opaque` came from `Box::into_raw` in `set_doc_event_handler`.
        let boxed = unsafe { Box::from_raw(opaque.cast::<DocEventHandlerState>()) };
        drop(boxed);
    }));
}

impl PdfDocument {
    /// Installs a document event handler (`pdf_set_doc_event_callback`) that receives only
    /// a fixed [`PdfDocEvent`] enum and performs no external side effects.
    ///
    /// Replaces any previously installed handler. If `handler` panics during a script, the
    /// panic is caught with [`std::panic::catch_unwind`] and reported as [`Error::MuPdf`]
    /// (`FZ_ERROR_ABORT`) without letting `longjmp` cross a Rust stack frame.
    pub fn set_doc_event_handler<F>(&mut self, handler: F) -> Result<(), Error>
    where
        F: FnMut(PdfDocEvent) + 'static,
    {
        let boxed = Box::new(DocEventHandlerState {
            handler: Box::new(handler),
            panicked: false,
        });
        let raw = Box::into_raw(boxed).cast::<c_void>();
        // SAFETY: `self.as_raw()` is valid for `&mut self`. Ownership of `raw` transfers to
        // `mupdf_pdf_set_doc_event_handler`, which either stores it on the document (freed
        // via `drop_doc_event_handler` on replacement, clear, or document drop) or frees it
        // immediately via `drop_doc_event_handler` on error.
        unsafe {
            ffi_try!(mupdf_pdf_set_doc_event_handler(
                context(),
                self.as_raw(),
                Some(doc_event_callback),
                Some(drop_doc_event_handler),
                raw
            ))
        }
    }

    /// Removes any document event handler previously installed on this document.
    pub fn clear_doc_event_handler(&mut self) -> Result<(), Error> {
        // SAFETY: `self.as_raw()` is valid for `&mut self`. Passing null callback clears
        // the callback and drops any previously installed handler state.
        unsafe {
            ffi_try!(mupdf_pdf_set_doc_event_handler(
                context(),
                self.as_raw(),
                None,
                None,
                std::ptr::null_mut()
            ))
        }
    }

    /// Runs a field's Keystroke (`/AA/K/JS`) script via `pdf_field_event_keystroke`.
    ///
    /// When JavaScript is not compiled in (`js` feature disabled), not enabled on this
    /// document, or the field has no keystroke script, the keystroke is accepted unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Nul`] if `event.value` or `event.change` contains an interior NUL,
    /// or [`Error::MuPdf`] if `field` is not a valid live form field belonging to this
    /// document, MuPDF raises an error, or a document-event callback panics.
    pub fn field_event_keystroke(
        &mut self,
        field: &PdfObject,
        event: KeystrokeEvent<'_>,
    ) -> Result<KeystrokeEventResult, Error> {
        let c_value = CString::new(event.value)?;
        let c_change = CString::new(event.change)?;
        let mut raw = mupdf_pdf_keystroke_result {
            accepted: 0,
            new_change: std::ptr::null_mut(),
            new_value: std::ptr::null_mut(),
            sel_start: 0,
            sel_end: 0,
        };
        // SAFETY: `self.as_raw()` and `field.inner` are valid for the duration of the call;
        // `&mut self` prevents aliasing the document or its doc-event handler; `c_value` and
        // `c_change` are NUL-terminated.
        unsafe {
            ffi_try!(mupdf_pdf_field_event_keystroke(
                context(),
                self.as_raw(),
                field.inner,
                c_value.as_ptr(),
                c_change.as_ptr(),
                event.sel_start as c_int,
                event.sel_end as c_int,
                c_int::from(event.will_commit),
                &raw mut raw
            ))
        }?;
        let new_change = OwnedCString(raw.new_change);
        let new_value = OwnedCString(raw.new_value);
        Ok(KeystrokeEventResult {
            accepted: raw.accepted != 0,
            new_change: new_change.to_option_string(),
            new_value: new_value.to_option_string(),
            sel_start: raw.sel_start,
            sel_end: raw.sel_end,
        })
    }

    /// Runs a field's Format (`/AA/F/JS`) script via `pdf_field_event_format`.
    ///
    /// Returns `Ok(None)` when JavaScript is not compiled in (`js` feature disabled), not
    /// enabled on this document, or the field has no format script.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MuPdf`] if `field` is not a valid live form field belonging to this
    /// document, MuPDF raises an error, or a document-event callback panics.
    pub fn field_event_format(&mut self, field: &PdfObject) -> Result<Option<String>, Error> {
        // SAFETY: `self.as_raw()` and `field.inner` are valid for the duration of the call;
        // `&mut self` prevents aliasing the document or its doc-event handler.
        let raw = unsafe {
            ffi_try!(mupdf_pdf_field_event_format(
                context(),
                self.as_raw(),
                field.inner
            ))
        }?;
        let owned = OwnedCString(raw);
        Ok(owned.to_option_string())
    }

    /// Runs a field's Validate (`/AA/V/JS`) script via `pdf_field_event_validate`.
    ///
    /// When JavaScript is not compiled in (`js` feature disabled), not enabled on this
    /// document, or the field has no validation script, returns
    /// `ValidateEventResult { accepted: true, new_value: None }`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Nul`] if `value` contains an interior NUL, or [`Error::MuPdf`] if
    /// `field` is not a valid live form field belonging to this document, MuPDF raises an
    /// error, or a document-event callback panics.
    pub fn field_event_validate(
        &mut self,
        field: &PdfObject,
        value: &str,
    ) -> Result<ValidateEventResult, Error> {
        let c_value = CString::new(value)?;
        let mut raw = mupdf_pdf_validate_result {
            accepted: 0,
            new_value: std::ptr::null_mut(),
        };
        // SAFETY: `self.as_raw()` and `field.inner` are valid for the duration of the call;
        // `&mut self` prevents aliasing the document or its doc-event handler; `c_value` is
        // NUL-terminated.
        unsafe {
            ffi_try!(mupdf_pdf_field_event_validate(
                context(),
                self.as_raw(),
                field.inner,
                c_value.as_ptr(),
                &raw mut raw
            ))
        }?;
        let new_value = OwnedCString(raw.new_value);
        Ok(ValidateEventResult {
            accepted: raw.accepted != 0,
            new_value: new_value.to_option_string(),
        })
    }

    /// Runs a field's Calculate (`/AA/C/JS`) script via `pdf_field_event_calculate`.
    ///
    /// When JavaScript is not compiled in (`js` feature disabled), not enabled on this
    /// document, or the field has no calculate script, this is a no-op.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MuPdf`] if `field` is not a valid live form field belonging to this
    /// document, MuPDF raises an error, or a document-event callback panics.
    pub fn field_event_calculate(&mut self, field: &PdfObject) -> Result<(), Error> {
        // SAFETY: `self.as_raw()` and `field.inner` are valid for the duration of the call;
        // `&mut self` prevents aliasing the document or its doc-event handler.
        unsafe {
            ffi_try!(mupdf_pdf_field_event_calculate(
                context(),
                self.as_raw(),
                field.inner
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    #[test]
    fn doc_event_trampoline_maps_all_six_variants_including_submit_and_ignores_unknown() {
        let mut doc = PdfDocument::new();
        let seen: Rc<RefCell<Vec<PdfDocEvent>>> = Rc::new(RefCell::new(Vec::new()));
        let seen_cb = Rc::clone(&seen);
        doc.set_doc_event_handler(move |event| {
            seen_cb.borrow_mut().push(event);
        })
        .unwrap();

        let raw_doc = doc.as_raw();
        let all_raw_types = [
            PDF_DOCUMENT_EVENT_ALERT as c_int,
            PDF_DOCUMENT_EVENT_PRINT as c_int,
            PDF_DOCUMENT_EVENT_LAUNCH_URL as c_int,
            PDF_DOCUMENT_EVENT_MAIL_DOC as c_int,
            PDF_DOCUMENT_EVENT_SUBMIT as c_int,
            PDF_DOCUMENT_EVENT_EXEC_MENU_ITEM as c_int,
            9999, // unknown event kind must be ignored safely
        ];

        unsafe {
            let cb = (*raw_doc).event_cb.expect("event_cb registered");
            let data = pdf_get_doc_event_callback_data(context(), raw_doc);
            for raw_type in all_raw_types {
                let mut evt = pdf_doc_event { type_: raw_type };
                cb(context(), raw_doc, &raw mut evt, data);
            }
        }

        assert_eq!(
            *seen.borrow(),
            vec![
                PdfDocEvent::Alert,
                PdfDocEvent::Print,
                PdfDocEvent::LaunchUrl,
                PdfDocEvent::MailDoc,
                PdfDocEvent::Submit,
                PdfDocEvent::ExecMenuItem,
            ]
        );
    }

    #[test]
    fn glue_rejects_null_pointers_with_argument_error() {
        let doc = PdfDocument::new();
        let err = unsafe {
            ffi_try!(mupdf_pdf_field_event_calculate(
                context(),
                doc.as_raw(),
                std::ptr::null_mut()
            ))
        }
        .unwrap_err();
        assert!(
            matches!(err, Error::MuPdf(ref e) if e.code == FZ_ERROR_ARGUMENT as i32),
            "expected FZ_ERROR_ARGUMENT, got {err:?}"
        );
    }

    #[test]
    fn panicking_drop_in_doc_event_handler_does_not_abort() {
        struct PanicOnDrop;
        impl Drop for PanicOnDrop {
            fn drop(&mut self) {
                panic!("drop panic must be caught before crossing into C");
            }
        }

        let mut doc = PdfDocument::new();
        let guard = PanicOnDrop;
        doc.set_doc_event_handler(move |_event| {
            let _keep = &guard;
        })
        .unwrap();
        doc.clear_doc_event_handler().unwrap();
    }
}
