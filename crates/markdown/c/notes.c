/* NotesHelper#render_markdown's renderer, built as the redcarpet gem builds
 * it (rc_render.c, rc_markdown.c):
 *
 *   Redcarpet::Render::HTML.new(escape_html: true, safe_links_only: true,
 *     hard_wrap: true, link_attributes: { target: "_blank", rel: "noopener" })
 *   Redcarpet::Markdown.new(renderer, autolink: true, tables: true,
 *     fenced_code_blocks: true, strikethrough: true, highlight: true,
 *     no_intra_emphasis: true, lax_spacing: true)
 *
 * with the gem's maximum nesting of 16. */
#include "markdown.h"
#include "html.h"

/* cb_link_attribute: ` key="value"` per hash entry, in hash order, without
 * escaping. */
static void link_attributes(struct buf *ob, const struct buf *url, void *opaque)
{
	(void)url;
	(void)opaque;
	BUFPUTSL(ob, " target=\"_blank\" rel=\"noopener\"");
}

struct buf *notes_markdown_render(const uint8_t *text, size_t size)
{
	struct sd_callbacks callbacks;
	struct html_renderopt options;
	struct sd_markdown *markdown;
	struct buf *ob;

	sdhtml_renderer(&callbacks, &options, HTML_ESCAPE | HTML_SAFELINK | HTML_HARD_WRAP);
	options.link_attributes = &link_attributes;

	markdown = sd_markdown_new(
		MKDEXT_NO_INTRA_EMPHASIS | MKDEXT_TABLES | MKDEXT_FENCED_CODE | MKDEXT_AUTOLINK |
		MKDEXT_STRIKETHROUGH | MKDEXT_HIGHLIGHT | MKDEXT_LAX_SPACING,
		16, &callbacks, &options);

	ob = bufnew(128);
	sd_markdown_render(ob, text, size, markdown);
	sd_markdown_free(markdown);
	return ob;
}

const uint8_t *notes_markdown_data(const struct buf *ob, size_t *size)
{
	*size = ob->size;
	return ob->data;
}

void notes_markdown_free(struct buf *ob)
{
	bufrelease(ob);
}
