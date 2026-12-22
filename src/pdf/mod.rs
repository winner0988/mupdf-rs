pub mod annotation;
pub mod document;
pub mod filter;
pub mod form_scripts;
pub mod graft_map;
pub mod intent;
pub mod layer;
pub mod links;
pub mod marked_content;
pub mod object;
pub mod page;
pub mod text_filter;
pub mod widget;

#[cfg(test)]
mod tests_annotation;

pub use annotation::{
    AnnotationArea, AnnotationBorderEffect, AnnotationBorderStyle, AnnotationDefaultAppearance,
    AnnotationFlags, AnnotationQuadPoints, AnnotationTextAlign, LineEndingStyle, PdfAnnotation,
    PdfAnnotationType, PdfRedactImageMethod, PdfRedactLineArtMethod, PdfRedactOptions,
    PdfRedactTextMethod,
};
pub use document::{
    EmbeddedFileInfo, EmbeddedFileOptions, Encryption, InsertPdfOptions, InsertPdfResult,
    InsertPosition, OptionalContentGroup, OptionalContentRef, PageLabelRule, PageLabelStyle,
    PageRange, PageSelection, PdfDocument, PdfWriteOptions, Permission,
};
pub use filter::PdfFilterOptions;
pub use form_scripts::{KeystrokeEvent, KeystrokeEventResult, PdfDocEvent, ValidateEventResult};
pub use graft_map::PdfGraftMap;
pub use intent::Intent;
pub use layer::{LayerConfigUiEntry, LayerConfigUiType};
pub use links::{
    DestPageResolver, FileSpec, LinkAction, PdfAction, PdfDestination, PdfLink, PdfLinkAnnot,
};
pub use marked_content::{
    InlineMarkedContentAltText, InlineMarkedContentAltTextScan, MarkedContentAltTextKey,
    MarkedContentAltTextLimits,
};
pub use object::{PdfArrayIter, PdfDictIter, PdfObject};
pub use page::{
    ExtractedImage, FontInfo, ImagePlacement, InsertFontOptions, InsertImageOptions, PageImageInfo,
    PageImageSource, PdfPage,
};
pub use text_filter::{TextFilterAction, TextFilterGlyph, TextFilterOptions, TextRenderMode};
pub use widget::{FieldFlags, PdfWidget, PdfWidgetIter, WidgetType};

#[must_use]
pub struct DocOperation<'a> {
    pub(crate) doc: &'a mut PdfDocument,
    success: bool,
}

impl<'a> DocOperation<'a> {
    pub(crate) fn begin(doc: &'a mut PdfDocument, name: &str) -> Result<Self, crate::Error> {
        doc.begin_operation(name)?;
        Ok(Self {
            doc,
            success: false,
        })
    }

    pub fn commit(mut self) -> Result<(), crate::Error> {
        self.doc.end_operation()?;
        self.success = true;
        Ok(())
    }
}

impl Drop for DocOperation<'_> {
    fn drop(&mut self) {
        if !self.success {
            let _ = self.doc.abandon_operation();
        }
    }
}
