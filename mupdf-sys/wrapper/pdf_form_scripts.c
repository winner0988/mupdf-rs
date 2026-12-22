#include "internal.h"

/*
 * Safe wrappers for PDF form field JavaScript events and document events
 * (winner0988/Pdf-reader#907, #238, ADR 0021).
 *
 * Nothing in MuPDF is changed: every call to pdf_field_event_* and
 * pdf_set_doc_event_callback is wrapped in fz_try, every returned string is
 * copied out of MuPDF's allocator before returning so no pointer into MuPDF
 * memory escapes, and document-event callbacks receive only a fixed enum and
 * convert Rust panics into FZ_ERROR_ABORT in C so longjmp never crosses a
 * Rust stack frame.
 */

typedef enum mupdf_pdf_doc_event_kind
{
    MUPDF_PDF_DOC_EVENT_ALERT = 0,
    MUPDF_PDF_DOC_EVENT_PRINT = 1,
    MUPDF_PDF_DOC_EVENT_LAUNCH_URL = 2,
    MUPDF_PDF_DOC_EVENT_MAIL_DOC = 3,
    MUPDF_PDF_DOC_EVENT_SUBMIT = 4,
    MUPDF_PDF_DOC_EVENT_EXEC_MENU_ITEM = 5,
} mupdf_pdf_doc_event_kind;

/*
 * Rust callback for document events: returns 0 on normal completion and a
 * negative value when the Rust callback panicked (caught via catch_unwind).
 */
typedef int (*mupdf_pdf_doc_event_fn)(void *opaque, mupdf_pdf_doc_event_kind kind);
typedef void (*mupdf_pdf_doc_event_drop_fn)(void *opaque);

typedef struct mupdf_pdf_keystroke_result
{
    int accepted;
    char *new_change;
    char *new_value;
    int sel_start;
    int sel_end;
} mupdf_pdf_keystroke_result;

typedef struct mupdf_pdf_validate_result
{
    int accepted;
    char *new_value;
} mupdf_pdf_validate_result;

typedef struct mupdf_pdf_doc_event_state
{
    mupdf_pdf_doc_event_fn callback;
    mupdf_pdf_doc_event_drop_fn drop_opaque;
    void *opaque;
    int panicked;
} mupdf_pdf_doc_event_state;

static char *dup_cstr_or_null(fz_context *ctx, const char *s)
{
    size_t len;
    char *copy;

    if (s == NULL)
        return NULL;

    len = strlen(s) + 1;
    copy = (char *)malloc(len);
    if (copy == NULL)
        fz_throw(ctx, FZ_ERROR_SYSTEM, "out of memory");
    memcpy(copy, s, len);
    return copy;
}

static void doc_event_trampoline(fz_context *ctx, pdf_document *doc, pdf_doc_event *evt, void *data)
{
    mupdf_pdf_doc_event_state *state = (mupdf_pdf_doc_event_state *)data;
    mupdf_pdf_doc_event_kind kind;
    int rc;

    (void)doc;
    if (state == NULL || state->callback == NULL || evt == NULL)
        return;

    if (state->panicked)
        fz_throw(ctx, FZ_ERROR_ABORT, "document event callback panicked");

    switch (evt->type)
    {
    case PDF_DOCUMENT_EVENT_ALERT:
        kind = MUPDF_PDF_DOC_EVENT_ALERT;
        break;
    case PDF_DOCUMENT_EVENT_PRINT:
        kind = MUPDF_PDF_DOC_EVENT_PRINT;
        break;
    case PDF_DOCUMENT_EVENT_LAUNCH_URL:
        kind = MUPDF_PDF_DOC_EVENT_LAUNCH_URL;
        break;
    case PDF_DOCUMENT_EVENT_MAIL_DOC:
        kind = MUPDF_PDF_DOC_EVENT_MAIL_DOC;
        break;
    case PDF_DOCUMENT_EVENT_SUBMIT:
        kind = MUPDF_PDF_DOC_EVENT_SUBMIT;
        break;
    case PDF_DOCUMENT_EVENT_EXEC_MENU_ITEM:
        kind = MUPDF_PDF_DOC_EVENT_EXEC_MENU_ITEM;
        break;
    default:
        return;
    }

    rc = state->callback(state->opaque, kind);
    if (rc < 0)
    {
        state->panicked = 1;
        fz_throw(ctx, FZ_ERROR_ABORT, "document event callback panicked");
    }
}

static void doc_event_free_state(fz_context *ctx, void *data)
{
    mupdf_pdf_doc_event_state *state = (mupdf_pdf_doc_event_state *)data;

    (void)ctx;
    if (state == NULL)
        return;

    if (state->drop_opaque != NULL)
        state->drop_opaque(state->opaque);
    free(state);
}

void mupdf_pdf_check_doc_event_panic(fz_context *ctx, pdf_document *doc)
{
    if (doc != NULL && doc->event_cb == doc_event_trampoline)
    {
        mupdf_pdf_doc_event_state *state =
            (mupdf_pdf_doc_event_state *)pdf_get_doc_event_callback_data(ctx, doc);
        if (state != NULL && state->panicked)
        {
            state->panicked = 0;
            fz_throw(ctx, FZ_ERROR_ABORT, "document event callback panicked");
        }
    }
}

void mupdf_pdf_set_doc_event_handler(
    fz_context *ctx,
    pdf_document *doc,
    mupdf_pdf_doc_event_fn callback,
    mupdf_pdf_doc_event_drop_fn drop_opaque,
    void *opaque,
    mupdf_error_t **errptr)
{
    mupdf_pdf_doc_event_state *state = NULL;
    int owns_opaque = (callback != NULL);

    fz_var(state);
    fz_var(owns_opaque);
    fz_try(ctx)
    {
        if (doc == NULL)
            fz_throw(ctx, FZ_ERROR_ARGUMENT, "document is null");

        if (callback == NULL)
        {
            pdf_set_doc_event_callback(ctx, doc, NULL, NULL, NULL);
        }
        else
        {
            state = (mupdf_pdf_doc_event_state *)malloc(sizeof(*state));
            if (state == NULL)
                fz_throw(ctx, FZ_ERROR_SYSTEM, "out of memory");
            state->callback = callback;
            state->drop_opaque = drop_opaque;
            state->opaque = opaque;
            state->panicked = 0;
            pdf_set_doc_event_callback(ctx, doc, doc_event_trampoline, doc_event_free_state, state);
            state = NULL;
            owns_opaque = 0;
        }
    }
    fz_catch(ctx)
    {
        if (state != NULL)
            free(state);
        if (owns_opaque && drop_opaque != NULL)
            drop_opaque(opaque);
        mupdf_save_error(ctx, errptr);
    }
}

static void validate_form_field(fz_context *ctx, pdf_document *doc, pdf_obj *field)
{
    pdf_document *owner = NULL;
    pdf_obj *resolved = NULL;
    pdf_obj *ft;

    if (doc == NULL || field == NULL)
        fz_throw(ctx, FZ_ERROR_ARGUMENT, "form field is null");

    fz_var(owner);
    owner = pdf_pin_document(ctx, field);
    fz_try(ctx)
    {
        if (owner != doc)
            fz_throw(ctx, FZ_ERROR_ARGUMENT, "form field does not belong to this document");
    }
    fz_always(ctx)
        pdf_drop_document(ctx, owner);
    fz_catch(ctx)
        fz_rethrow(ctx);

    if (pdf_is_indirect(ctx, field))
    {
        int num = pdf_to_num(ctx, field);
        if (num <= 0 || num >= pdf_xref_len(ctx, doc))
            fz_throw(ctx, FZ_ERROR_ARGUMENT, "form field object %d is out of range", num);
        resolved = pdf_resolve_indirect(ctx, field);
        if (resolved == NULL || pdf_is_null(ctx, resolved))
            fz_throw(ctx, FZ_ERROR_ARGUMENT, "form field object %d does not exist or was deleted", num);
    }
    else
    {
        int parent_num = pdf_obj_parent_num(ctx, field);
        if (parent_num > 0)
        {
            pdf_obj *loaded = NULL;
            int alive = 0;
            fz_var(loaded);
            fz_var(alive);
            fz_try(ctx)
            {
                loaded = pdf_load_object(ctx, doc, parent_num);
                alive = (loaded != NULL && !pdf_is_null(ctx, loaded));
            }
            fz_always(ctx)
                pdf_drop_obj(ctx, loaded);
            fz_catch(ctx)
                fz_rethrow(ctx);
            if (!alive)
                fz_throw(ctx, FZ_ERROR_ARGUMENT, "form field object %d was deleted", parent_num);
        }
        resolved = field;
    }

    if (!pdf_is_dict(ctx, resolved))
        fz_throw(ctx, FZ_ERROR_ARGUMENT, "form field object is not a dictionary");

    ft = pdf_dict_get_inheritable(ctx, resolved, PDF_NAME(FT));
    if (!pdf_name_eq(ctx, ft, PDF_NAME(Btn)) &&
        !pdf_name_eq(ctx, ft, PDF_NAME(Tx)) &&
        !pdf_name_eq(ctx, ft, PDF_NAME(Ch)) &&
        !pdf_name_eq(ctx, ft, PDF_NAME(Sig)))
        fz_throw(ctx, FZ_ERROR_ARGUMENT, "PDF object is not a form field (missing or invalid /FT)");
}

void mupdf_pdf_field_event_keystroke(
    fz_context *ctx,
    pdf_document *doc,
    pdf_obj *field,
    const char *value,
    const char *change,
    int sel_start,
    int sel_end,
    int will_commit,
    mupdf_pdf_keystroke_result *out,
    mupdf_error_t **errptr)
{
    pdf_keystroke_event evt;
    char *new_change = NULL;
    char *new_value = NULL;
    int accepted = 0;

    if (out != NULL)
        memset(out, 0, sizeof(*out));
    memset(&evt, 0, sizeof(evt));

    fz_var(evt);
    fz_var(new_change);
    fz_var(new_value);
    fz_try(ctx)
    {
        if (out == NULL)
            fz_throw(ctx, FZ_ERROR_ARGUMENT, "keystroke result pointer is null");
        if (value == NULL || change == NULL)
            fz_throw(ctx, FZ_ERROR_ARGUMENT, "keystroke value or change is null");

        validate_form_field(ctx, doc, field);

        evt.value = value;
        evt.change = change;
        evt.selStart = sel_start;
        evt.selEnd = sel_end;
        evt.willCommit = will_commit != 0;

        accepted = pdf_field_event_keystroke(ctx, doc, field, &evt);
        mupdf_pdf_check_doc_event_panic(ctx, doc);

        new_change = dup_cstr_or_null(ctx, evt.newChange);
        new_value = dup_cstr_or_null(ctx, evt.newValue);

        out->accepted = accepted != 0;
        out->new_change = new_change;
        out->new_value = new_value;
        out->sel_start = evt.selStart;
        out->sel_end = evt.selEnd;
        new_change = NULL;
        new_value = NULL;
    }
    fz_always(ctx)
    {
        fz_free(ctx, evt.newChange);
        fz_free(ctx, evt.newValue);
    }
    fz_catch(ctx)
    {
        free(new_change);
        free(new_value);
        mupdf_save_error(ctx, errptr);
    }
}

char *mupdf_pdf_field_event_format(
    fz_context *ctx,
    pdf_document *doc,
    pdf_obj *field,
    mupdf_error_t **errptr)
{
    char *raw = NULL;
    char *copy = NULL;

    fz_var(raw);
    fz_var(copy);
    fz_try(ctx)
    {
        validate_form_field(ctx, doc, field);
        raw = pdf_field_event_format(ctx, doc, field);
        mupdf_pdf_check_doc_event_panic(ctx, doc);
        copy = dup_cstr_or_null(ctx, raw);
    }
    fz_always(ctx)
        fz_free(ctx, raw);
    fz_catch(ctx)
    {
        free(copy);
        copy = NULL;
        mupdf_save_error(ctx, errptr);
    }
    return copy;
}

void mupdf_pdf_field_event_validate(
    fz_context *ctx,
    pdf_document *doc,
    pdf_obj *field,
    const char *value,
    mupdf_pdf_validate_result *out,
    mupdf_error_t **errptr)
{
    char *raw_newvalue = NULL;
    char *copy = NULL;
    int accepted = 0;

    if (out != NULL)
        memset(out, 0, sizeof(*out));

    fz_var(raw_newvalue);
    fz_var(copy);
    fz_try(ctx)
    {
        if (out == NULL)
            fz_throw(ctx, FZ_ERROR_ARGUMENT, "validate result pointer is null");
        if (value == NULL)
            fz_throw(ctx, FZ_ERROR_ARGUMENT, "validate value is null");

        validate_form_field(ctx, doc, field);
        accepted = pdf_field_event_validate(ctx, doc, field, value, &raw_newvalue);
        mupdf_pdf_check_doc_event_panic(ctx, doc);
        copy = dup_cstr_or_null(ctx, raw_newvalue);

        out->accepted = accepted != 0;
        out->new_value = copy;
        copy = NULL;
    }
    fz_always(ctx)
        fz_free(ctx, raw_newvalue);
    fz_catch(ctx)
    {
        free(copy);
        mupdf_save_error(ctx, errptr);
    }
}

void mupdf_pdf_field_event_calculate(
    fz_context *ctx,
    pdf_document *doc,
    pdf_obj *field,
    mupdf_error_t **errptr)
{
    TRY_CATCH_VOID(
        validate_form_field(ctx, doc, field);
        pdf_field_event_calculate(ctx, doc, field);
        mupdf_pdf_check_doc_event_panic(ctx, doc)
    );
}
