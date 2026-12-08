#include "internal.h"

/*
 * Alternate text in the inline property lists of marked content (winner0988/Pdf-reader#803).
 *
 * The two redaction functions below are added to MuPDF by the
 * marked_content_alt_text_patches in build.rs. This wrapper is compiled against MuPDF's
 * unpatched public headers, which do not declare them.
 */
int pdf_redact_page_strip_marked_content_alt_text(fz_context *ctx, pdf_document *doc, pdf_page *page, pdf_redact_options *redact_opts);
int pdf_apply_redaction_strip_marked_content_alt_text(fz_context *ctx, pdf_annot *annot, pdf_redact_options *redact_opts);

bool mupdf_pdf_redact_page_strip_marked_content_alt_text(fz_context *ctx, pdf_page *page, pdf_redact_options *opts, mupdf_error_t **errptr)
{
    TRY_CATCH(bool, false, pdf_redact_page_strip_marked_content_alt_text(ctx, page->doc, page, opts));
}

bool mupdf_pdf_apply_redaction_strip_marked_content_alt_text(fz_context *ctx, pdf_annot *annot, pdf_redact_options *opts, mupdf_error_t **errptr)
{
    TRY_CATCH(bool, false, pdf_apply_redaction_strip_marked_content_alt_text(ctx, annot, opts));
}

/*
 * A read-only reader of the same content: the /ActualText, /Alt and /E of the inline property
 * lists of BDC and DP in a page's content streams and in the Form XObjects they draw, at any
 * depth. Named property lists (/Span /MC0 BDC) are not reported: they live in /Resources
 * /Properties, which the caller can walk as objects. Patterns, soft masks, Type 3 glyphs and
 * annotation appearances are not read, as the redaction does not rewrite them either.
 *
 * Each finding is an array [key value depth]: key is /ActualText, /Alt or /E, value a copy of
 * the string (null when the value is not a string), depth 0 for the page's own content, 1 for a
 * form it draws, and so on.
 */
typedef struct
{
    pdf_processor super;
    pdf_document *doc;
    fz_cookie *cookie;
    pdf_obj *found;
    pdf_cycle_list *forms; /* the forms being read, innermost first */
    int depth;
    int max_depth;
    int form_count;
    int max_forms;
    int max_entries;
} alt_text_reader;

static void
reader_record(fz_context *ctx, alt_text_reader *r, pdf_obj *props)
{
    pdf_obj *keys[3];
    int i;

    /* Only an inline property list: the operand itself is a dictionary. A name refers to
     * /Resources /Properties. */
    if (!pdf_is_dict(ctx, props))
        return;

    keys[0] = PDF_NAME(ActualText);
    keys[1] = PDF_NAME(Alt);
    keys[2] = PDF_NAME(E);
    for (i = 0; i < 3; i++)
    {
        pdf_obj *value = pdf_dict_get(ctx, props, keys[i]);
        pdf_obj *entry;

        if (!value)
            continue;
        if (pdf_array_len(ctx, r->found) >= r->max_entries)
            fz_throw(ctx, FZ_ERROR_LIMIT, "more than %d alternate texts in marked content", r->max_entries);
        entry = pdf_array_push_array(ctx, r->found, 3);
        pdf_array_push(ctx, entry, keys[i]);
        if (pdf_is_string(ctx, value))
            pdf_array_push_drop(ctx, entry, pdf_new_string(ctx, pdf_to_str_buf(ctx, value), pdf_to_str_len(ctx, value)));
        else
            pdf_array_push(ctx, entry, PDF_NULL);
        pdf_array_push_int(ctx, entry, r->depth);
    }
}

static void
reader_BDC(fz_context *ctx, pdf_processor *proc, const char *tag, pdf_obj *raw, pdf_obj *cooked)
{
    (void)tag;
    (void)cooked;
    reader_record(ctx, (alt_text_reader *)proc, raw);
}

static void
reader_DP(fz_context *ctx, pdf_processor *proc, const char *tag, pdf_obj *raw, pdf_obj *cooked)
{
    (void)tag;
    (void)cooked;
    reader_record(ctx, (alt_text_reader *)proc, raw);
}

static void
reader_Do_form(fz_context *ctx, pdf_processor *proc, const char *name, pdf_obj *xobj)
{
    alt_text_reader *r = (alt_text_reader *)proc;
    pdf_cycle_list cycle;
    pdf_cycle_list *outer = r->forms;
    pdf_obj *res;

    (void)name;

    /* A form that draws itself, directly or through others, was read when it was entered. */
    if (pdf_cycle(ctx, &cycle, outer, xobj))
        return;
    if (r->depth >= r->max_depth)
        fz_throw(ctx, FZ_ERROR_LIMIT, "Form XObjects nested deeper than %d", r->max_depth);
    if (r->form_count >= r->max_forms)
        fz_throw(ctx, FZ_ERROR_LIMIT, "more than %d Form XObjects drawn", r->max_forms);
    r->form_count++;

    /* A form without resources of its own uses those of the content that draws it. */
    res = pdf_xobject_resources(ctx, xobj);
    if (!res && proc->rstack)
        res = proc->rstack->resources;

    r->forms = &cycle;
    r->depth++;
    fz_try(ctx)
        pdf_process_contents(ctx, proc, r->doc, res, xobj, r->cookie, NULL);
    fz_always(ctx)
    {
        r->depth--;
        r->forms = outer;
    }
    fz_catch(ctx)
        fz_rethrow(ctx);
}

/*
 * Returns the findings, or NULL with *errptr set. *content_errors is the number of syntax errors
 * MuPDF's interpreter skipped (it stops reading a stream after 100 of them).
 */
pdf_obj *mupdf_pdf_page_inline_marked_content_alt_text(fz_context *ctx, pdf_page *page, int max_depth, int max_forms, int max_entries, int *content_errors, mupdf_error_t **errptr)
{
    alt_text_reader *r = NULL;
    pdf_obj *found = NULL;
    fz_cookie cookie = { 0 };

    fz_var(r);
    fz_var(found);

    *content_errors = 0;
    fz_try(ctx)
    {
        if (max_depth < 0 || max_forms < 0 || max_entries < 0)
            fz_throw(ctx, FZ_ERROR_ARGUMENT, "marked content alt text limits must not be negative");
        found = pdf_new_array(ctx, page->doc, 8);
        r = (alt_text_reader *)pdf_new_processor(ctx, sizeof *r);
        r->super.op_BDC = reader_BDC;
        r->super.op_DP = reader_DP;
        r->super.op_Do_form = reader_Do_form;
        r->doc = page->doc;
        r->cookie = &cookie;
        r->found = found;
        r->max_depth = max_depth;
        r->max_forms = max_forms;
        r->max_entries = max_entries;
        pdf_process_contents(ctx, &r->super, page->doc, pdf_page_resources(ctx, page), pdf_page_contents(ctx, page), &cookie, NULL);
        pdf_close_processor(ctx, &r->super);
        *content_errors = cookie.errors + cookie.incomplete;
    }
    fz_always(ctx)
        pdf_drop_processor(ctx, (pdf_processor *)r);
    fz_catch(ctx)
    {
        pdf_drop_obj(ctx, found);
        mupdf_save_error(ctx, errptr);
        return NULL;
    }
    return found;
}
