use crate::state::VersyxDeskWorkbench;
use crate::theme;
use gpui::{
    AnyElement, Context, Font, FontFeatures, FontStyle, FontWeight, Hsla,
    InteractiveElement as _, InteractiveText, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, StrikethroughStyle, Styled as _, StyledText, TextRun,
    UnderlineStyle, div, prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::scroll::{Scrollbar, ScrollbarShow};
use gpui_component::tooltip::Tooltip;
use gpui_component::{Icon, IconName};
use markdown::ParseOptions;
use markdown::mdast::{self, AlignKind, Node};
use std::collections::HashMap;
use std::ops::Range;

/// Returns `true` only for well-formed `http://` or `https://` URLs with a non-empty host
/// and no whitespace or control characters, preventing arbitrary protocol handlers
/// (`file://`, `javascript:`, `ms-msdt:`, etc.) from being launched via `cx.open_url`.
pub(crate) fn is_safe_external_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_ascii_control() || c.is_control() || c.is_whitespace())
    {
        return false;
    }

    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }

    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or("");
    if authority.is_empty() {
        return false;
    }

    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, hp)| hp);
    if host_port.is_empty() {
        return false;
    }

    if let Some(after_open) = host_port.strip_prefix('[') {
        let Some((ipv6_host, suffix)) = after_open.split_once(']') else {
            return false;
        };
        if ipv6_host.is_empty() {
            return false;
        }
        return suffix.is_empty()
            || suffix
                .strip_prefix(':')
                .is_some_and(|port| port.bytes().all(|b| b.is_ascii_digit()));
    }

    let (host, port) = match host_port.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (host_port, None),
    };
    if host.is_empty() || host.bytes().all(|b| b == b'.') {
        return false;
    }
    if let Some(port) = port
        && !port.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkdownVariant {
    /// Full assistant response typography with generous breathing room.
    Response,
    /// Compact density for collapsible step reasoning & trace drawers.
    Compact,
}

#[derive(Debug, Clone, Copy)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    link: bool,
    base_color: Hsla,
    base_weight: FontWeight,
}

struct InlineBuilder {
    text: String,
    runs: Vec<TextRun>,
    links: Vec<(Range<usize>, String)>,
}

impl InlineBuilder {
    fn new() -> Self {
        Self {
            text: String::new(),
            runs: Vec::new(),
            links: Vec::new(),
        }
    }

    fn push_chunk(&mut self, s: &str, style: InlineStyle, link_url: Option<&str>) {
        if s.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(s);
        let end = self.text.len();

        let family = if style.code {
            theme::MONO_FONT
        } else {
            theme::UI_FONT
        };

        let weight = if style.bold {
            FontWeight::SEMIBOLD
        } else {
            style.base_weight
        };

        let font_style = if style.italic && !style.code {
            FontStyle::Italic
        } else {
            FontStyle::Normal
        };

        let color = if style.link {
            rgba(0x93c5fdff).into()
        } else if style.strike {
            theme::text_dim()
        } else if style.code || style.bold {
            theme::text_white()
        } else if style.italic {
            theme::text_secondary()
        } else {
            style.base_color
        };

        let background_color = if style.code {
            Some(rgba(0xffffff14).into())
        } else {
            None
        };

        let underline = if style.link {
            Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(rgba(0x93c5fd88).into()),
                wavy: false,
            })
        } else {
            None
        };

        let strikethrough = if style.strike {
            Some(StrikethroughStyle {
                thickness: px(1.),
                color: Some(theme::text_dim()),
            })
        } else {
            None
        };

        self.runs.push(TextRun {
            len: end - start,
            font: Font {
                family: family.into(),
                features: FontFeatures::default(),
                fallbacks: None,
                weight,
                style: font_style,
            },
            color,
            background_color,
            underline,
            strikethrough,
        });

        if let Some(url) = link_url {
            self.links.push((start..end, url.to_string()));
        }
    }

    fn push_nodes(
        &mut self,
        nodes: &[Node],
        style: InlineStyle,
        link_url: Option<&str>,
        defs: &HashMap<String, String>,
    ) {
        for node in nodes {
            match node {
                Node::Text(t) => {
                    self.push_chunk(&t.value, style, link_url);
                }
                Node::InlineCode(c) => {
                    let mut code_style = style;
                    code_style.code = true;
                    // Thin hair-spaces give inline code spans clean horizontal padding inside their pill
                    let padded = format!("\u{2009}{}\u{2009}", c.value);
                    self.push_chunk(&padded, code_style, link_url);
                }
                Node::Strong(s) => {
                    let mut next = style;
                    next.bold = true;
                    self.push_nodes(&s.children, next, link_url, defs);
                }
                Node::Emphasis(e) => {
                    let mut next = style;
                    next.italic = true;
                    self.push_nodes(&e.children, next, link_url, defs);
                }
                Node::Delete(d) => {
                    let mut next = style;
                    next.strike = true;
                    self.push_nodes(&d.children, next, link_url, defs);
                }
                Node::Link(l) => {
                    let mut next = style;
                    next.link = true;
                    self.push_nodes(&l.children, next, Some(&l.url), defs);
                }
                Node::LinkReference(lr) => {
                    let url = defs.get(&lr.identifier.to_lowercase()).map(String::as_str);
                    let mut next = style;
                    if url.is_some() {
                        next.link = true;
                    }
                    self.push_nodes(&lr.children, next, url, defs);
                }
                Node::Break(_) => {
                    self.push_chunk("\n", style, link_url);
                }
                Node::Image(img) => {
                    let label = if img.alt.trim().is_empty() {
                        img.url.as_str()
                    } else {
                        img.alt.as_str()
                    };
                    let mut next = style;
                    next.italic = true;
                    self.push_chunk(&format!("[{label}]"), next, Some(&img.url));
                }
                Node::Html(h) => {
                    let cleaned = h.value.trim();
                    if cleaned.eq_ignore_ascii_case("<br>")
                        || cleaned.eq_ignore_ascii_case("<br/>")
                        || cleaned.eq_ignore_ascii_case("<br />")
                    {
                        self.push_chunk("\n", style, link_url);
                    } else if !cleaned.is_empty() {
                        self.push_chunk(cleaned, style, link_url);
                    }
                }
                Node::InlineMath(m) => {
                    let mut next = style;
                    next.code = true;
                    self.push_chunk(&format!("\u{2009}{}\u{2009}", m.value), next, link_url);
                }
                Node::Paragraph(p) => {
                    self.push_nodes(&p.children, style, link_url, defs);
                }
                _ => {}
            }
        }
    }

    fn into_element(self, id: (&'static str, usize)) -> AnyElement {
        if self.text.is_empty() || self.runs.is_empty() {
            return div().into_any_element();
        }
        let styled = StyledText::new(self.text).with_runs(self.runs);
        if self.links.is_empty() {
            styled.into_any_element()
        } else {
            let (ranges, urls): (Vec<_>, Vec<_>) = self.links.into_iter().unzip();
            InteractiveText::new(id, styled)
                .on_click(ranges, move |ix, _, cx| {
                    if let Some(url) = urls.get(ix) {
                        let trimmed = url.trim();
                        if is_safe_external_url(trimmed) {
                            cx.open_url(trimmed);
                        } else {
                            tracing::warn!(url = %trimmed, "Blocked unsafe markdown link URL");
                        }
                    }
                })
                .into_any_element()
        }
    }
}

struct RenderCtx<'a> {
    wb: &'a VersyxDeskWorkbench,
    scope_id: usize,
    variant: MarkdownVariant,
    defs: HashMap<String, String>,
    counter: usize,
}

impl<'a> RenderCtx<'a> {
    fn next_id(&mut self) -> usize {
        self.counter = self.counter.wrapping_add(1);
        self.scope_id
            .wrapping_mul(31)
            .wrapping_add(self.counter)
    }

    fn body_size(&self) -> f32 {
        match self.variant {
            MarkdownVariant::Response => theme::TEXT_SM,
            MarkdownVariant::Compact => theme::TEXT_XS,
        }
    }

    fn body_line_height(&self) -> f32 {
        match self.variant {
            MarkdownVariant::Response => 21.0,
            MarkdownVariant::Compact => 18.0,
        }
    }

    fn block_gap(&self) -> f32 {
        match self.variant {
            MarkdownVariant::Response => 10.0,
            MarkdownVariant::Compact => 6.0,
        }
    }

    fn prose_color(&self) -> Hsla {
        match self.variant {
            MarkdownVariant::Response => rgba(0xe6e6e6ff).into(),
            MarkdownVariant::Compact => theme::text_secondary(),
        }
    }
}

fn collect_definitions(node: &Node, out: &mut HashMap<String, String>) {
    match node {
        Node::Definition(def) => {
            out.insert(def.identifier.to_lowercase(), def.url.clone());
        }
        Node::Root(r) => {
            for c in &r.children {
                collect_definitions(c, out);
            }
        }
        Node::Blockquote(b) => {
            for c in &b.children {
                collect_definitions(c, out);
            }
        }
        Node::List(l) => {
            for c in &l.children {
                collect_definitions(c, out);
            }
        }
        Node::ListItem(li) => {
            for c in &li.children {
                collect_definitions(c, out);
            }
        }
        _ => {}
    }
}

fn plain_text_len(nodes: &[Node]) -> usize {
    nodes
        .iter()
        .map(|n| match n {
            Node::Text(t) => t.value.chars().count(),
            Node::InlineCode(c) => c.value.chars().count() + 2,
            Node::Strong(s) => plain_text_len(&s.children),
            Node::Emphasis(e) => plain_text_len(&e.children),
            Node::Delete(d) => plain_text_len(&d.children),
            Node::Link(l) => plain_text_len(&l.children),
            Node::LinkReference(lr) => plain_text_len(&lr.children),
            Node::Paragraph(p) => plain_text_len(&p.children),
            Node::TableCell(tc) => plain_text_len(&tc.children),
            _ => 0,
        })
        .sum()
}

pub fn render_markdown(
    wb: &VersyxDeskWorkbench,
    scope_id: usize,
    source: &str,
    variant: MarkdownVariant,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return div().into_any_element();
    }

    let Ok(ast) = markdown::to_mdast(trimmed, &ParseOptions::gfm()) else {
        return div()
            .w_full()
            .min_w_0()
            .text_size(px(match variant {
                MarkdownVariant::Response => theme::TEXT_SM,
                MarkdownVariant::Compact => theme::TEXT_XS,
            }))
            .line_height(px(match variant {
                MarkdownVariant::Response => 21.,
                MarkdownVariant::Compact => 18.,
            }))
            .text_color(theme::text_primary())
            .child(trimmed.to_string())
            .into_any_element();
    };

    let mut defs = HashMap::new();
    collect_definitions(&ast, &mut defs);

    let mut rctx = RenderCtx {
        wb,
        scope_id,
        variant,
        defs,
        counter: 0,
    };

    let nodes = match &ast {
        Node::Root(root) => &root.children[..],
        other => std::slice::from_ref(other),
    };

    let elements: Vec<AnyElement> = nodes
        .iter()
        .filter_map(|node| render_block(node, 0, &mut rctx, cx))
        .collect();

    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(rctx.block_gap()))
        .children(elements)
        .into_any_element()
}

fn render_inline_nodes(
    nodes: &[Node],
    base_color: Hsla,
    base_weight: FontWeight,
    rctx: &mut RenderCtx<'_>,
) -> AnyElement {
    let mut builder = InlineBuilder::new();
    let style = InlineStyle {
        bold: false,
        italic: false,
        strike: false,
        code: false,
        link: false,
        base_color,
        base_weight,
    };
    builder.push_nodes(nodes, style, None, &rctx.defs);
    let id = rctx.next_id();
    builder.into_element(("md-in", id))
}

fn render_block(
    node: &Node,
    depth: usize,
    rctx: &mut RenderCtx<'_>,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> Option<AnyElement> {
    match node {
        Node::Definition(_) => None,
        Node::Paragraph(p) => {
            let color = rctx.prose_color();
            let content = render_inline_nodes(&p.children, color, FontWeight::NORMAL, rctx);
            Some(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(rctx.body_size()))
                    .line_height(px(rctx.body_line_height()))
                    .text_color(color)
                    .child(content)
                    .into_any_element(),
            )
        }
        Node::Heading(h) => {
            let compact = rctx.variant == MarkdownVariant::Compact;
            let (size_px, lh_px, weight, color, pt_px, underline_rule) = match h.depth {
                1 => (
                    if compact { 14.0 } else { 15.5 },
                    if compact { 20.0 } else { 22.0 },
                    FontWeight::BOLD,
                    theme::text_white(),
                    4.0,
                    !compact,
                ),
                2 => (
                    if compact { 13.0 } else { 14.5 },
                    if compact { 19.0 } else { 21.0 },
                    FontWeight::SEMIBOLD,
                    theme::text_white(),
                    3.0,
                    false,
                ),
                3 => (
                    if compact { 12.5 } else { 13.5 },
                    19.5,
                    FontWeight::SEMIBOLD,
                    theme::text_white(),
                    2.0,
                    false,
                ),
                _ => (
                    rctx.body_size(),
                    rctx.body_line_height(),
                    FontWeight::MEDIUM,
                    theme::text_primary(),
                    1.0,
                    false,
                ),
            };
            let content = render_inline_nodes(&h.children, color, weight, rctx);
            Some(
                div()
                    .w_full()
                    .min_w_0()
                    .pt(px(pt_px))
                    .when(underline_rule, |d| {
                        d.pb(px(5.))
                            .border_b_1()
                            .border_color(theme::border_subtle())
                    })
                    .text_size(px(size_px))
                    .line_height(px(lh_px))
                    .font_weight(weight)
                    .text_color(color)
                    .child(content)
                    .into_any_element(),
            )
        }
        Node::List(list) => {
            let start = list.start.unwrap_or(1);
            let item_gap = if rctx.variant == MarkdownVariant::Response {
                7.0
            } else {
                4.5
            };
            let mut items = Vec::with_capacity(list.children.len());
            for (ix, child) in list.children.iter().enumerate() {
                if let Node::ListItem(li) = child {
                    items.push(render_list_item(
                        li,
                        list.ordered,
                        start + ix as u32,
                        depth,
                        rctx,
                        cx,
                    ));
                }
            }
            Some(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(item_gap))
                    .when(depth > 0, |d| d.pl(px(14.)).pt(px(3.)))
                    .children(items)
                    .into_any_element(),
            )
        }
        Node::Code(code) => Some(render_code_block(code, rctx, cx)),
        Node::Table(table) => Some(render_table(table, rctx)),
        Node::Blockquote(bq) => {
            let inner: Vec<AnyElement> = bq
                .children
                .iter()
                .filter_map(|c| render_block(c, depth, rctx, cx))
                .collect();
            Some(
                div()
                    .w_full()
                    .min_w_0()
                    .pl(px(11.))
                    .pr(px(9.))
                    .py(px(7.))
                    .rounded_r_md()
                    .bg(rgba(0xffffff05))
                    .border_l_2()
                    .border_color(theme::border_strong())
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .text_color(theme::text_secondary())
                    .children(inner)
                    .into_any_element(),
            )
        }
        Node::ThematicBreak(_) => Some(
            div()
                .w_full()
                .h(px(1.))
                .my(px(3.))
                .bg(theme::border_subtle())
                .into_any_element(),
        ),
        Node::Html(h) => {
            let txt = h.value.trim();
            if txt.is_empty() {
                None
            } else {
                Some(
                    div()
                        .w_full()
                        .min_w_0()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_XS))
                        .text_color(theme::text_muted())
                        .child(txt.to_string())
                        .into_any_element(),
                )
            }
        }
        Node::Math(m) => Some(
            div()
                .w_full()
                .min_w_0()
                .rounded(px(8.))
                .bg(rgba(0x070707ff))
                .border_1()
                .border_color(theme::border_subtle())
                .px(px(10.))
                .py(px(8.))
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_XS))
                .text_color(theme::text_primary())
                .child(m.value.clone())
                .into_any_element(),
        ),
        _ => None,
    }
}

fn render_list_item(
    li: &mdast::ListItem,
    ordered: bool,
    ordinal: u32,
    depth: usize,
    rctx: &mut RenderCtx<'_>,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let marker: AnyElement = if let Some(checked) = li.checked {
        div()
            .flex_none()
            .mt(px(4.))
            .size(px(13.))
            .rounded(px(3.))
            .border_1()
            .border_color(if checked {
                theme::signal_live_border()
            } else {
                theme::border_strong()
            })
            .bg(if checked {
                theme::signal_live_bg()
            } else {
                theme::bg_input()
            })
            .flex()
            .items_center()
            .justify_center()
            .when(checked, |b| {
                b.child(
                    Icon::new(IconName::Check)
                        .size(px(9.))
                        .text_color(theme::signal_live_text()),
                )
            })
            .into_any_element()
    } else if ordered {
        div()
            .flex_none()
            .min_w(px(18.))
            .pt(px(1.))
            .font_family(theme::MONO_FONT)
            .text_size(px(11.5))
            .line_height(px(rctx.body_line_height() - 1.0))
            .text_color(theme::text_muted())
            .child(format!("{ordinal}."))
            .into_any_element()
    } else {
        let dot_mt = if rctx.variant == MarkdownVariant::Response {
            8.5
        } else {
            7.0
        };
        div()
            .flex_none()
            .w(px(10.))
            .pt(px(dot_mt))
            .flex()
            .justify_center()
            .child(if depth == 0 {
                div()
                    .size(px(4.5))
                    .rounded_full()
                    .bg(rgba(0x7c7c7cff))
            } else {
                div()
                    .size(px(4.5))
                    .rounded_full()
                    .border_1()
                    .border_color(rgba(0x7c7c7cff))
            })
            .into_any_element()
    };

    let body_blocks: Vec<AnyElement> = li
        .children
        .iter()
        .filter_map(|child| render_block(child, depth + 1, rctx, cx))
        .collect();

    div()
        .w_full()
        .min_w_0()
        .pl(px(2.))
        .flex()
        .items_start()
        .gap(px(8.))
        .child(marker)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(5.))
                .children(body_blocks),
        )
        .into_any_element()
}

/// Wraps wide horizontal content (Markdown tables, code blocks, Mermaid diagrams) in an
/// auto-height, independently horizontally scrollable frame with an always-visible scrollbar
/// whenever content exceeds the sidebar width.
pub(crate) fn scrollable_x_container(
    wb: &VersyxDeskWorkbench,
    scroll_key: usize,
    pad_for_scrollbar: bool,
    content: impl IntoElement,
) -> AnyElement {
    let handle = wb.md_scroll_handle(scroll_key);
    div()
        .relative()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .child(
            div()
                .id(("md-xscroll", scroll_key))
                .w_full()
                .flex()
                .flex_row()
                .overflow_x_scroll()
                .track_scroll(&handle)
                .when(pad_for_scrollbar, |d| d.pb(px(12.)))
                .child(content),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .child(
                    Scrollbar::horizontal(&handle)
                        .id(("md-xsb", scroll_key))
                        .scrollbar_show(ScrollbarShow::Always),
                ),
        )
        .into_any_element()
}

fn render_code_block(
    code: &mdast::Code,
    rctx: &mut RenderCtx<'_>,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let block_id = rctx.next_id();
    let lang = code
        .lang
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("code")
        .to_string();

    if lang.eq_ignore_ascii_case("mermaid") {
        return crate::mermaid::render_mermaid_block(rctx.wb, block_id, &code.value, cx);
    }

    let copy_tag = format!("md-code:{block_id}");
    let copied = rctx.wb.is_copied(&copy_tag);
    let raw_code = code.value.clone();
    let copy_code = raw_code.clone();
    let copy_tag_click = copy_tag.clone();
    let longest_line = raw_code.lines().map(|l| l.chars().count()).max().unwrap_or(0);
    let needs_x_scroll = longest_line > 42;

    div()
        .w_full()
        .min_w_0()
        .rounded(px(theme::RADIUS_SM))
        .bg(rgba(0x070707ff))
        .border_1()
        .border_color(theme::border_hairline())
        .overflow_hidden()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .px(px(10.))
                .py(px(5.))
                .bg(rgba(0xffffff06))
                .border_b_1()
                .border_color(theme::border_subtle())
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(theme::text_dim())
                        .child(lang),
                )
                .child(
                    div()
                        .id(("md-copy-code", block_id))
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(theme::RADIUS_SM))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(theme::TEXT_2XS))
                        .text_color(if copied {
                            theme::signal_live_text()
                        } else {
                            theme::text_muted()
                        })
                        .cursor_pointer()
                        .hover(|s| {
                            s.bg(theme::bg_hover())
                                .text_color(theme::text_primary())
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.copy_to_local(&copy_tag_click, &copy_code, cx);
                        }))
                        .child(
                            Icon::new(if copied {
                                IconName::Check
                            } else {
                                IconName::Copy
                            })
                            .size(px(11.5))
                            .text_color(if copied {
                                theme::signal_live_text()
                            } else {
                                theme::text_muted()
                            }),
                        )
                        .child(if copied { "Copied" } else { "Copy" }),
                ),
        )
        .child(scrollable_x_container(
            rctx.wb,
            block_id,
            needs_x_scroll,
            div()
                .min_w_full()
                .flex_none()
                .p(px(10.))
                .font_family(theme::MONO_FONT)
                .text_size(px(theme::TEXT_XS))
                .line_height(px(18.))
                .text_color(theme::text_primary())
                .whitespace_nowrap()
                .child(raw_code),
        ))
        .into_any_element()
}

fn render_table(table: &mdast::Table, rctx: &mut RenderCtx<'_>) -> AnyElement {
    let table_id = rctx.next_id();
    let mut rows_data: Vec<&mdast::TableRow> = Vec::with_capacity(table.children.len());
    for child in &table.children {
        if let Node::TableRow(r) = child {
            rows_data.push(r);
        }
    }
    if rows_data.is_empty() {
        return div().into_any_element();
    }

    let col_count = rows_data
        .iter()
        .map(|r| r.children.len())
        .max()
        .unwrap_or(0);
    if col_count == 0 {
        return div().into_any_element();
    }

    // Compute readable minimum pixel width per column from header/cell text length so
    // narrow tables fill 100% cleanly and wide tables scroll smoothly horizontally without
    // crushing columns into unreadable narrow slivers.
    let mut col_max_len = vec![4usize; col_count];
    for row in &rows_data {
        for (ix, cell) in row.children.iter().enumerate() {
            let len = plain_text_len(std::slice::from_ref(cell));
            if len > col_max_len[ix] {
                col_max_len[ix] = len;
            }
        }
    }
    let col_widths: Vec<f32> = col_max_len
        .into_iter()
        .map(|l| ((l as f32) * 7.6 + 24.0).clamp(74.0, 220.0))
        .collect();
    let table_min_w: f32 = col_widths.iter().sum();

    let total_rows = rows_data.len();
    let mut rendered_rows = Vec::with_capacity(total_rows);

    for (row_ix, row) in rows_data.iter().enumerate() {
        let is_header = row_ix == 0;
        let is_last_row = row_ix + 1 == total_rows;
        let zebra = !is_header && row_ix % 2 == 0;

        let mut cells = Vec::with_capacity(col_count);
        for (col_ix, &col_w) in col_widths.iter().enumerate() {
            let align = table
                .align
                .get(col_ix)
                .copied()
                .unwrap_or(AlignKind::None);

            let cell_color = if is_header {
                theme::text_secondary()
            } else {
                theme::text_primary()
            };
            let cell_weight = if is_header {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            };

            let cell_content = match row.children.get(col_ix) {
                Some(Node::TableCell(tc)) => {
                    render_inline_nodes(&tc.children, cell_color, cell_weight, rctx)
                }
                _ => div().into_any_element(),
            };

            cells.push(
                div()
                    .w(px(col_w))
                    .min_w(px(col_w))
                    .flex_grow()
                    .map(|mut d| {
                        d.style().flex_grow = Some(col_w);
                        d
                    })
                    .flex_shrink_0()
                    .px(px(9.))
                    .py(px(if is_header { 7. } else { 6.5 }))
                    .flex()
                    .items_start()
                    .when(align == AlignKind::Center, |d| {
                        d.justify_center().text_center()
                    })
                    .when(align == AlignKind::Right, |d| {
                        d.justify_end().text_right()
                    })
                    .text_size(px(if is_header { 11.5 } else { theme::TEXT_XS }))
                    .line_height(px(17.))
                    .font_weight(cell_weight)
                    .text_color(cell_color)
                    .child(cell_content),
            );
        }

        rendered_rows.push(
            div()
                .w_full()
                .flex()
                .flex_row()
                .when(is_header, |d| {
                    d.bg(rgba(0xffffff08))
                        .border_b_1()
                        .border_color(theme::border_hairline())
                })
                .when(!is_header && !is_last_row, |d| {
                    d.border_b_1().border_color(rgba(0xffffff0b))
                })
                .when(zebra, |d| d.bg(rgba(0xffffff03)))
                .children(cells),
        );
    }

    let table_inner = div()
        .min_w_full()
        .w(px(table_min_w))
        .flex_none()
        .flex()
        .flex_col()
        .children(rendered_rows);

    div()
        .w_full()
        .min_w_0()
        .rounded(px(theme::RADIUS_SM))
        .bg(theme::bg_input())
        .border_1()
        .border_color(theme::border_subtle())
        .overflow_hidden()
        .child(scrollable_x_container(
            rctx.wb,
            table_id,
            table_min_w > 300.0,
            table_inner,
        ))
        .into_any_element()
}

/// Renders a sleek ChatGPT/Codex-style borderless copy icon button for assistant responses.
pub fn render_copy_response_button(
    wb: &VersyxDeskWorkbench,
    button_id: (&'static str, usize),
    copy_tag: String,
    raw_text: String,
    cx: &mut Context<VersyxDeskWorkbench>,
) -> AnyElement {
    let copied = wb.is_copied(&copy_tag);
    div()
        .id(button_id)
        .h(px(24.))
        .px(px(if copied { 7. } else { 5. }))
        .rounded(px(theme::RADIUS_SM))
        .flex()
        .items_center()
        .gap(px(5.))
        .cursor_pointer()
        .text_color(if copied {
            theme::signal_live_text()
        } else {
            theme::text_dim()
        })
        .hover(|s| {
            s.bg(theme::bg_hover())
                .text_color(theme::text_primary())
        })
        .tooltip(move |window, cx| {
            Tooltip::new(if copied { "Copied!" } else { "Copy response" }).build(window, cx)
        })
        .on_click(cx.listener(move |this, _, _, cx| {
            this.copy_to_local(&copy_tag, &raw_text, cx);
        }))
        .child(
            Icon::new(if copied {
                IconName::Check
            } else {
                IconName::Copy
            })
            .size(px(13.))
            .text_color(if copied {
                theme::signal_live_text()
            } else {
                theme::text_muted()
            }),
        )
        .when(copied, |b| {
            b.child(
                div()
                    .text_size(px(theme::TEXT_2XS))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::signal_live_text())
                    .child("Copied"),
            )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_builder_keeps_utf8_run_lengths_exact() {
        let md = "Hello **Computer and OS** — `HOMESERVER` (`C:\\Program Files\\PowerShell\\7`) *v7.6.11* ~~old~~ [Versyx](https://versyx.digital).";
        let ast = markdown::to_mdast(md, &ParseOptions::gfm()).expect("parse gfm");
        let mut defs = HashMap::new();
        collect_definitions(&ast, &mut defs);

        let Node::Root(root) = ast else {
            panic!("expected root");
        };
        let Node::Paragraph(p) = &root.children[0] else {
            panic!("expected paragraph");
        };

        let mut b = InlineBuilder::new();
        b.push_nodes(
            &p.children,
            InlineStyle {
                bold: false,
                italic: false,
                strike: false,
                code: false,
                link: false,
                base_color: theme::text_primary(),
                base_weight: FontWeight::NORMAL,
            },
            None,
            &defs,
        );

        let sum_len: usize = b.runs.iter().map(|r| r.len).sum();
        assert_eq!(sum_len, b.text.len());
        assert_eq!(b.links.len(), 1);
        assert_eq!(b.links[0].1, "https://versyx.digital");
        assert!(b.runs.iter().any(|r| r.font.family.as_ref() == theme::MONO_FONT));
        assert!(b.runs.iter().any(|r| r.font.weight == FontWeight::SEMIBOLD));
    }

    #[test]
    fn gfm_table_and_lists_parse_cleanly() {
        let md = "Intro line.\n\n- **Drive** — `C:`\n- **Uptime** — 7 days\n\n| Fixed drive | File system | Capacity | Free |\n|---|---|---:|---:|\n| `C:` (system) | NTFS | 475.1 GiB | 97.6 GiB |\n| `D:` | NTFS | 1,863.0 GiB | 259.2 GiB |\n";
        let ast = markdown::to_mdast(md, &ParseOptions::gfm()).expect("parse gfm");
        let Node::Root(root) = ast else {
            panic!("expected root");
        };
        assert_eq!(root.children.len(), 3);
        assert!(matches!(root.children[0], Node::Paragraph(_)));
        assert!(matches!(root.children[1], Node::List(_)));
        assert!(matches!(root.children[2], Node::Table(_)));
    }

    #[test]
    fn external_url_guard_allows_only_safe_http_and_https_urls() {
        let safe = [
            "https://github.com/versyxdigital/versyxdesk/releases/tag/v0.1.3",
            "http://example.com",
            "HTTPS://VERSYX.DIGITAL/docs?ref=release&lang=en#install",
            "  https://versyx.digital/versyxdesk  ",
            "http://127.0.0.1:4680/api/health",
            "https://[::1]:8443/status",
        ];
        for url in safe {
            assert!(is_safe_external_url(url), "expected safe URL: {url:?}");
        }

        let unsafe_urls = [
            "",
            "   ",
            "https://",
            "http://",
            "https:///path/only",
            "https://?query=only",
            "https://#frag",
            "https://:443/path",
            "https://user@/path",
            "https://[]/path",
            "https://[unclosed/path",
            "https://example.com:notaport/path",
            "https://.../path",
            "https://example.com/with space",
            "https://example.com/with\ttab",
            "https://example.com/with\nnewline",
            "https://example.com/\x07bell",
            "\x00https://example.com",
            "file:///C:/Windows/System32/cmd.exe",
            "FILE://localhost/c$/windows/win.ini",
            "javascript:alert(1)",
            "javascript://comment%0aalert(1)",
            "ms-msdt:/id%20PCWDiagnostic",
            "ms-msdt://exploit",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:msgbox(1)",
            "ftp://example.com/file.zip",
            "smb://192.0.2.1/share/payload.exe",
            "mailto:security@versyx.digital",
            "//example.com/protocol-relative",
            "C:\\Windows\\System32\\calc.exe",
            "\\\\192.0.2.1\\share\\run.bat",
        ];
        for url in unsafe_urls {
            assert!(!is_safe_external_url(url), "expected unsafe URL to be blocked: {url:?}");
        }
    }
}
