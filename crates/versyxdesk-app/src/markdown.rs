use crate::state::VersyxDeskWorkbench;
use crate::theme;
use gpui::{
    AnyElement, App, ClickEvent, ClipboardItem, Context, FontWeight, HighlightStyle, ImageSource,
    InteractiveElement as _, IntoElement, MouseButton, Overflow, ParentElement as _, RenderOnce,
    ScrollHandle, SharedUri, StatefulInteractiveElement as _, StyleRefinement, Styled as _, Window,
    div, prelude::FluentBuilder as _, px, rems, rgba,
};
use gpui_component::scroll::{Scrollbar, ScrollbarMode};
use gpui_component::text::{
    InlineElement, InlineRenderContext, MarkdownExtensions, MarkdownNode, MarkdownParseContext,
    MarkdownPlugin, SelectionFormat, TextView, TextViewStyle,
};
use gpui_component::tooltip::Tooltip;
use gpui_component::{GlobalState, Icon, IconName};
use markdown::mdast::Node;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Delegates to `versyxdesk_core::updater::sanitize_external_url` so only canonical
/// `http://` or `https://` URLs without raw quotes, backslashes, userinfo, or control
/// characters can be passed to `cx.open_url`.
pub(crate) fn sanitize_external_url(raw: &str) -> Option<String> {
    versyxdesk_core::updater::sanitize_external_url(raw)
}

/// Only primary/middle mouse clicks, keyboard activations, and non-long-press taps should open
/// external Markdown links — never right-clicks (which open the chat context menu).
pub(crate) fn should_open_markdown_link_click(evt: &ClickEvent) -> bool {
    match evt {
        ClickEvent::Mouse(click) => {
            matches!(click.up.button, MouseButton::Left | MouseButton::Middle)
        }
        ClickEvent::Keyboard(_) => true,
        ClickEvent::Touch(click) => !click.long_press,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkdownVariant {
    /// Full assistant response typography with generous breathing room.
    Response,
    /// Compact density for collapsible step reasoning & trace drawers.
    Compact,
}

struct MermaidBlockData {
    block_id: usize,
    source: String,
    parsed: Option<crate::mermaid::MermaidDiagram>,
}

fn parse_mermaid_mdast_node(node: &Node) -> Option<MarkdownNode> {
    let Node::Code(code) = node else {
        return None;
    };
    let is_mermaid = code
        .lang
        .as_deref()
        .map(str::trim)
        .is_some_and(|l| l.eq_ignore_ascii_case("mermaid"));
    if !is_mermaid {
        return None;
    }
    let mut h = DefaultHasher::new();
    code.value.hash(&mut h);
    if let Some(pos) = node.position() {
        pos.start.offset.hash(&mut h);
        pos.end.offset.hash(&mut h);
    }
    let block_id = h.finish() as usize;
    let raw = code.value.clone();
    let parsed = crate::mermaid::parse_mermaid(&raw);
    let fenced = format!("```mermaid\n{raw}\n```");
    Some(
        MarkdownNode::new(
            "mermaid",
            MermaidBlockData {
                block_id,
                source: raw.clone(),
                parsed,
            },
        )
        .text(raw)
        .markdown(fenced),
    )
}

/// Neutralizes untrusted Markdown images (`![alt](url)` / `![alt][ref]`) into safe plain `[alt]`
/// inline text so neither inline `data:image/*` payloads (unbounded base64/SVG decoding) nor
/// remote URLs can ever decode untrusted bytes or leak data via network image requests.
struct SafeImageFallbackPlugin;

fn parse_safe_image_node(node: &Node) -> Option<MarkdownNode> {
    match node {
        Node::Image(img) => {
            let label = if img.alt.trim().is_empty() {
                "image"
            } else {
                img.alt.trim()
            };
            let plain = format!("[{label}]");
            Some(
                MarkdownNode::new("safe-image", ())
                    .text(plain)
                    .markdown(format!("![{}]({})", img.alt, img.url)),
            )
        }
        Node::ImageReference(img_ref) => {
            let label = if img_ref.alt.trim().is_empty() {
                let id = img_ref.identifier.trim();
                if id.is_empty() { "image" } else { id }
            } else {
                img_ref.alt.trim()
            };
            let plain = format!("[{label}]");
            Some(
                MarkdownNode::new("safe-image", ())
                    .text(plain)
                    .markdown(format!("![{}][{}]", img_ref.alt, img_ref.identifier)),
            )
        }
        _ => None,
    }
}

impl MarkdownPlugin for SafeImageFallbackPlugin {
    fn is_block(&self) -> bool {
        false
    }

    fn name(&self) -> &str {
        "safe-image"
    }

    fn parse(&self, node: &Node, _cx: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        parse_safe_image_node(node)
    }

    fn render_inline(
        &self,
        _node: &MarkdownNode,
        _context: &InlineRenderContext,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<InlineElement> {
        // Return `None` so `TextView` falls back to selectable atomic plain text (`[alt]`).
        None
    }
}

fn versyx_markdown_extensions() -> MarkdownExtensions {
    static EXT: OnceLock<MarkdownExtensions> = OnceLock::new();
    EXT.get_or_init(|| {
        MarkdownExtensions::default()
            .raw_html(false)
            .parser_revision(2)
            .plugin(SafeImageFallbackPlugin)
            .block_parser(|node, _| parse_mermaid_mdast_node(node))
            .block_renderer("mermaid", |node, window, cx| {
                if let Some(data) = node.data::<MermaidBlockData>() {
                    crate::mermaid::render_mermaid_block_view(
                        data.block_id,
                        &data.source,
                        data.parsed.as_ref(),
                        window,
                        cx,
                    )
                } else {
                    div().into_any_element()
                }
            })
    })
    .clone()
}

fn build_text_view_style(variant: MarkdownVariant) -> TextViewStyle {
    let compact = variant == MarkdownVariant::Compact;
    // Wrap code lines inside the narrow Agent sidebar so long commands/paths stay 100% visible
    // and mouse-selectable without hidden horizontal clipping.
    let code_block = StyleRefinement::default()
        .bg(rgba(0x070707ff))
        .border_1()
        .border_color(theme::border_hairline())
        .rounded(px(theme::RADIUS_SM))
        .px(px(10.))
        .pt(px(30.))
        .pb(px(10.))
        .text_size(px(theme::TEXT_XS))
        .line_height(px(18.))
        .text_color(theme::text_primary());

    let mut table = StyleRefinement::default()
        .bg(theme::bg_input())
        .border_1()
        .border_color(theme::border_subtle())
        .rounded(px(theme::RADIUS_SM));
    table.overflow.x = Some(Overflow::Scroll);

    let table_head = StyleRefinement::default()
        .bg(rgba(0xffffff08))
        .text_color(theme::text_secondary())
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD);

    let table_cell = StyleRefinement::default()
        .text_size(px(theme::TEXT_XS))
        .line_height(px(17.))
        .text_color(theme::text_primary());

    let inline_code = HighlightStyle {
        color: Some(theme::text_white()),
        background_color: Some(rgba(0xffffff14).into()),
        ..Default::default()
    };

    let mut style = TextViewStyle::default()
        .paragraph_gap(if compact { rems(0.375) } else { rems(0.625) })
        .heading_font_size(move |level, _| {
            px(match (compact, level) {
                (false, 1) => 15.5,
                (false, 2) => 14.5,
                (false, 3) => 13.5,
                (false, _) => theme::TEXT_SM,
                (true, 1) => 14.0,
                (true, 2) => 13.0,
                (true, 3) => 12.5,
                (true, _) => theme::TEXT_XS,
            })
        })
        .code_block(code_block)
        .table(table)
        .table_head(table_head)
        .table_cell(table_cell)
        .inline_code(inline_code);
    style.is_dark = true;
    style
}

fn cached_text_view_style(variant: MarkdownVariant) -> TextViewStyle {
    static RESPONSE: OnceLock<TextViewStyle> = OnceLock::new();
    static COMPACT: OnceLock<TextViewStyle> = OnceLock::new();
    match variant {
        MarkdownVariant::Response => RESPONSE
            .get_or_init(|| build_text_view_style(MarkdownVariant::Response))
            .clone(),
        MarkdownVariant::Compact => COMPACT
            .get_or_init(|| build_text_view_style(MarkdownVariant::Compact))
            .clone(),
    }
}

fn cached_blockquote_style() -> StyleRefinement {
    static STYLE: OnceLock<StyleRefinement> = OnceLock::new();
    STYLE
        .get_or_init(|| {
            StyleRefinement::default()
                .bg(rgba(0xffffff05))
                .border_color(theme::border_strong())
                .rounded_r(px(theme::RADIUS_SM))
                .py(px(5.))
                .pr(px(8.))
                .text_color(theme::text_secondary())
        })
        .clone()
}

fn cached_inline_code_style() -> StyleRefinement {
    static STYLE: OnceLock<StyleRefinement> = OnceLock::new();
    STYLE
        .get_or_init(|| {
            StyleRefinement::default()
                .font_family(theme::MONO_FONT)
                .text_color(theme::text_white())
                .bg(rgba(0xffffff14))
                .rounded(px(theme::RADIUS_XS))
        })
        .clone()
}

/// Deferred `RenderOnce` element so `window.use_keyed_state` executes *after* `CodeBlock` pushes
/// its per-span `block_element_id` onto the GPUI element-ID stack — ensuring identical fenced code
/// blocks in the same message keep independent `"Copied"` states.
#[derive(IntoElement)]
struct CodeBlockCopyActions {
    raw_code: String,
    lang: String,
}

impl RenderOnce for CodeBlockCopyActions {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let copied_state = window.use_keyed_state("md-code-copied", cx, |_, _| None::<Instant>);
        let copied = copied_state
            .read(cx)
            .is_some_and(|exp| Instant::now() < exp);

        let copied_state_click = copied_state.clone();
        let raw_code = self.raw_code;

        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(6.))
            .py(px(2.))
            .rounded(px(theme::RADIUS_SM))
            .bg(rgba(0x0c0c0ce8))
            .border_1()
            .border_color(theme::border_subtle())
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(10.5))
                    .text_color(theme::text_dim())
                    .child(self.lang),
            )
            .child(
                div()
                    .id("md-code-copy-btn")
                    .px(px(5.))
                    .py(px(1.5))
                    .rounded(px(theme::RADIUS_XS))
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
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        GlobalState::suppress_text_selection(cx);
                    })
                    .on_click(move |_, window, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(raw_code.clone()));
                        let exp = Instant::now() + Duration::from_millis(1800);
                        copied_state_click.update(cx, |s, cx| {
                            *s = Some(exp);
                            cx.notify();
                        });
                        window.refresh();
                        let weak = copied_state_click.downgrade();
                        window
                            .spawn(cx, async move |cx| {
                                cx.background_executor()
                                    .timer(Duration::from_millis(1850))
                                    .await;
                                let _ = cx.update(|window, cx| {
                                    let _ = weak.update(cx, |s, cx| {
                                        if s.is_some_and(|t| Instant::now() >= t) {
                                            *s = None;
                                            cx.notify();
                                        }
                                    });
                                    window.refresh();
                                });
                            })
                            .detach();
                    })
                    .child(
                        Icon::new(if copied {
                            IconName::Check
                        } else {
                            IconName::Copy
                        })
                        .size(px(11.))
                        .text_color(if copied {
                            theme::signal_live_text()
                        } else {
                            theme::text_muted()
                        }),
                    )
                    .child(if copied { "Copied" } else { "Copy" }),
            )
    }
}

/// Renders rich, highlight-selectable GFM Markdown (with native Mermaid diagram blocks,
/// wrapped code blocks with 1-click Copy, horizontally scrollable tables, neutralized untrusted
/// images, and strict `http://`/`https://` link filtering) backed by `gpui-component`'s
/// window-scoped `TextView` selection engine.
pub fn render_markdown(scope_id: usize, source: &str, variant: MarkdownVariant) -> AnyElement {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return div().into_any_element();
    }

    let (body_size, body_lh, prose_color) = match variant {
        MarkdownVariant::Response => (theme::TEXT_SM, 21.0, rgba(0xe6e6e6ff).into()),
        MarkdownVariant::Compact => (theme::TEXT_XS, 18.0, theme::text_secondary()),
    };

    TextView::markdown(("md-view", scope_id), trimmed.to_string())
        .selectable(true)
        .selection_format(SelectionFormat::Plain)
        .style(cached_text_view_style(variant))
        .blockquote_style(cached_blockquote_style())
        .inline_code_style(cached_inline_code_style())
        .markdown_extensions(versyx_markdown_extensions())
        // Defense-in-depth alongside `SafeImageFallbackPlugin`: never decode data URLs or fetch remote images.
        .image_source(|_| ImageSource::from(SharedUri::from("")))
        .link(|link, _| {
            sanitize_external_url(link.url.as_ref()).map(|safe| link.clone().url(safe))
        })
        .code_block_actions(|code, _window, _cx| {
            let lang = code
                .lang()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "code".to_string());
            CodeBlockCopyActions {
                raw_code: code.code().to_string(),
                lang,
            }
        })
        .on_link_click(|url, evt, _window, cx| {
            if !should_open_markdown_link_click(evt) {
                return;
            }
            if let Some(safe_url) = sanitize_external_url(url.as_ref()) {
                cx.open_url(&safe_url);
            } else {
                tracing::warn!(url = %url.trim(), "Blocked unsafe markdown link URL");
            }
        })
        .w_full()
        .min_w_0()
        .text_size(px(body_size))
        .line_height(px(body_lh))
        .text_color(prose_color)
        .into_any_element()
}

/// Wraps wide horizontal content (Mermaid diagrams, Help Drawer config snippets) in an
/// auto-height, independently horizontally scrollable frame with an always-visible scrollbar
/// whenever content exceeds the panel width.
pub(crate) fn scrollable_x_container(
    wb: &VersyxDeskWorkbench,
    scroll_key: usize,
    pad_for_scrollbar: bool,
    content: impl IntoElement,
) -> AnyElement {
    let handle = wb.md_scroll_handle(scroll_key);
    scrollable_x_container_with_handle(scroll_key, handle, pad_for_scrollbar, content)
}

pub(crate) fn scrollable_x_container_with_handle(
    scroll_key: usize,
    handle: ScrollHandle,
    pad_for_scrollbar: bool,
    content: impl IntoElement,
) -> AnyElement {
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
                        .mode(ScrollbarMode::Always),
                ),
        )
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
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            GlobalState::suppress_text_selection(cx);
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
    use markdown::ParseOptions;
    use std::sync::Arc;

    #[test]
    fn mermaid_block_parser_extracts_diagram_and_pre_parses_graph() {
        let md = "Intro.\n\n```mermaid\nflowchart TD\n  A --> B\n```\n\n```rust\nfn main() {}\n```";
        let ast = markdown::to_mdast(md, &ParseOptions::gfm()).expect("parse gfm");
        let Node::Root(root) = ast else {
            panic!("expected root");
        };
        let parsed: Vec<_> = root
            .children
            .iter()
            .filter_map(parse_mermaid_mdast_node)
            .collect();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name(), "mermaid");
        assert_eq!(parsed[0].as_text(), "flowchart TD\n  A --> B");
        assert_eq!(
            parsed[0].as_markdown(),
            "```mermaid\nflowchart TD\n  A --> B\n```"
        );
        let data = parsed[0]
            .data::<MermaidBlockData>()
            .expect("mermaid payload");
        assert_eq!(data.source, "flowchart TD\n  A --> B");
        assert!(data.parsed.is_some());
    }

    #[test]
    fn safe_image_plugin_neutralizes_data_urls_and_remote_images() {
        let md = "See ![Diagram](data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=) and ![](https://evil.example/leak.png) and ![RefAlt][img1].\n\n[img1]: https://evil.example/ref.png";
        let ast = markdown::to_mdast(md, &ParseOptions::gfm()).expect("parse gfm");
        let Node::Root(root) = ast else {
            panic!("expected root");
        };
        let Node::Paragraph(p) = &root.children[0] else {
            panic!("expected paragraph");
        };
        let replaced: Vec<_> = p
            .children
            .iter()
            .filter_map(parse_safe_image_node)
            .collect();
        assert_eq!(replaced.len(), 3);
        assert_eq!(replaced[0].as_text(), "[Diagram]");
        assert_eq!(replaced[1].as_text(), "[image]");
        assert_eq!(replaced[2].as_text(), "[RefAlt]");
    }

    #[test]
    fn link_click_filter_rejects_right_click_and_long_press() {
        let mk_mouse = |button: MouseButton| {
            ClickEvent::Mouse(gpui::MouseClickEvent {
                down: gpui::MouseDownEvent {
                    button,
                    position: gpui::Point::default(),
                    modifiers: gpui::Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                },
                up: gpui::MouseUpEvent {
                    button,
                    position: gpui::Point::default(),
                    modifiers: gpui::Modifiers::default(),
                    click_count: 1,
                },
            })
        };
        assert!(should_open_markdown_link_click(&mk_mouse(MouseButton::Left)));
        assert!(should_open_markdown_link_click(&mk_mouse(
            MouseButton::Middle
        )));
        assert!(!should_open_markdown_link_click(&mk_mouse(
            MouseButton::Right
        )));
    }

    #[test]
    fn text_view_styles_are_dark_and_cache_shared_resources() {
        for variant in [MarkdownVariant::Response, MarkdownVariant::Compact] {
            let style = cached_text_view_style(variant);
            assert!(style.is_dark);
            assert_eq!(style.code_block.overflow.x, None);
            assert_eq!(style.table.overflow.x, Some(Overflow::Scroll));
            assert!(Arc::ptr_eq(
                &style.highlight_theme,
                &cached_text_view_style(variant).highlight_theme
            ));
        }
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
            (
                "https://github.com/versyxdigital/versyxdesk/releases/tag/v0.1.3",
                "https://github.com/versyxdigital/versyxdesk/releases/tag/v0.1.3",
            ),
            ("http://example.com", "http://example.com/"),
            (
                "HTTPS://VERSYX.DIGITAL/docs?ref=release&lang=en#install",
                "https://versyx.digital/docs?ref=release&lang=en#install",
            ),
            (
                "  https://versyx.digital/versyxdesk  ",
                "https://versyx.digital/versyxdesk",
            ),
            (
                "http://127.0.0.1:4680/api/health",
                "http://127.0.0.1:4680/api/health",
            ),
            ("https://[::1]:8443/status", "https://[::1]:8443/status"),
        ];
        for (raw, expected) in safe {
            assert_eq!(
                sanitize_external_url(raw).as_deref(),
                Some(expected),
                "expected canonical safe URL for: {raw:?}"
            );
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
            "https://github.com@evil.com/releases",
            "https://user:pass@example.com/path",
            "https://[]/path",
            "https://[unclosed/path",
            "https://[not-ipv6]/path",
            "https://example.com:",
            "https://example.com:/path",
            "https://[::1]:",
            "https://[::1]:/path",
            "https://example.com:99999/path",
            "https://example.com:notaport/path",
            "https://.../path",
            "https://example.com/\"--flag",
            "https://example.com/path\\windows",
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
            assert!(
                sanitize_external_url(url).is_none(),
                "expected unsafe URL to be blocked: {url:?}"
            );
        }
    }
}
