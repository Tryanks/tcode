use crate::ui_prelude::*;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use crate::session::Focus;
use crate::widgets::copy::CopiedMark;
use fuju::{Point, Rect, Size};

use crate::scene::Scroller;

use crate::motion::Instant;

use super::{
    link_target::LinkTarget,
    mermaid,
    nodes::{BlockNode, TextPosition},
    render::{self, RootItem},
    selection::{Membership, PaintedRuns, RunOrigin, SelectionDocument, span_in_run},
    stream_fade::{FadeFrame, Fades, StreamFade},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PendingLinkMenu {
    pub(super) target: LinkTarget,
    pub(super) text: SmolStr,
    pub(super) raw_url: SmolStr,
}

#[derive(Clone, Default)]
pub(super) struct CodeScroll {
    pub(super) handle: Scroller,
    pub(super) width: Rc<Cell<f32>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum PendingContextTarget {
    Link(PendingLinkMenu),
    CodeBlock {
        code: String,
        lang: Option<SmolStr>,
    },
    Image {
        url: std::sync::Arc<str>,
        title: String,
    },
    Diagram {
        code: String,
        picture: Option<std::sync::Arc<crate::scene::Frames>>,
    },
    Math {
        path: String,
        latex: String,
        show_source: Option<bool>,
    },
}

pub type ImageSourceFn = Rc<dyn Fn(&str) -> Option<crate::store::images::RemoteImage>>;
pub type ImageStandInFn = Rc<
    dyn Fn(
        &str,
        &str,
        &mut crate::session::Surface,
        &mut crate::session::ClientUi,
    ) -> Option<crate::scene::Widget>,
>;

#[derive(Clone)]
pub struct ImageResolver {
    pub source: ImageSourceFn,
    pub pending: ImageStandInFn,
}

pub struct MarkdownState {
    pub(super) focus_handle: Focus,
    pub(super) bounds: Rect,
    pub(super) compact_headings: bool,
    pub(super) base_dir: Option<PathBuf>,
    pub(super) image_host: crate::store::ImageHost,
    pub(super) image_resolver: Option<ImageResolver>,
    pub(super) hover: crate::motion::ListHover,
    pub(super) pending_context: Option<PendingContextTarget>,
    pub(super) copied: CopiedMark,
    pub(super) math_sources: std::collections::HashSet<String>,
    pub(super) diagram_sources: std::collections::HashSet<String>,
    pub(super) diagrams: mermaid::Diagrams,
    pub(super) pages: HashMap<String, crate::chat::components::visualize::Visual>,
    pub(super) page_resizes: Vec<crate::session::Subscription>,
    held: String,
    pub(super) streaming: bool,
    last_append_burst: bool,
    pub(super) link_press_origin: Option<Point>,
    text: String,
    parsed: Rc<BlockNode>,
    pub(super) items: Rc<[RootItem]>,
    root_block_starts: Option<Vec<usize>>,
    defines_links: bool,
    item_heights: Rc<RefCell<render::ItemHeights>>,
    image_sizes: HashMap<String, Size>,
    glides: RefCell<HashMap<String, crate::motion::GlideState>>,
    code_scrolls: RefCell<HashMap<String, CodeScroll>>,
    motion: crate::motion::owned::Owned,
    layout_revision: usize,
    pub(super) selection: Option<Membership>,
    highlighted_span: Option<Range<usize>>,
    highlighted: Option<(TextPosition, TextPosition)>,
    owns_selection: bool,
    own_selection_focus_out: Option<crate::session::Subscription>,
    pub(super) runs: PaintedRuns,
    drawn: bool,
    scene: crate::motion::InScene,
    stream_fade: StreamFade,
    fade_frame: Option<Rc<FadeFrame>>,
    render_fallback: Arc<AtomicBool>,
}

#[derive(Clone, Debug)]
pub struct QuoteOpened {
    pub source: tcode_core::quote::QuoteSource,
    pub text: String,
}

impl crate::session::Emits<QuoteOpened> for MarkdownState {}

impl MarkdownState {
    pub fn new(text: &str, cx: &mut ModelCx<Self>) -> Self {
        let parsed_document = super::parse::parse_document(text);
        Self::from_parsed(text, parsed_document, cx)
    }

    pub(crate) fn from_parsed(
        text: &str,
        parsed_document: super::parse::ParsedDocument,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let parsed = parsed_document.root;
        let items = root_items(&parsed);
        Self {
            focus_handle: cx.focus_handle(),
            bounds: Rect::default(),
            compact_headings: false,
            base_dir: None,
            image_host: crate::store::ImageHost::NONE,
            image_resolver: None,
            hover: crate::motion::ListHover::new(crate::material::HOVER),
            pending_context: None,
            copied: CopiedMark::default(),
            math_sources: Default::default(),
            diagram_sources: Default::default(),
            diagrams: mermaid::Diagrams::default(),
            pages: HashMap::new(),
            page_resizes: Vec::new(),
            held: String::new(),
            streaming: false,
            last_append_burst: false,
            link_press_origin: None,
            text: text.to_string(),
            parsed: Rc::new(parsed),
            root_block_starts: parsed_document.root_starts,
            defines_links: parsed_document.defines_links,
            item_heights: Rc::new(RefCell::new(render::ItemHeights::new(items.len()))),
            items,
            image_sizes: HashMap::new(),
            glides: RefCell::default(),
            code_scrolls: RefCell::default(),
            motion: Default::default(),
            layout_revision: 0,
            selection: None,
            highlighted_span: None,
            highlighted: None,
            owns_selection: false,
            own_selection_focus_out: None,
            runs: PaintedRuns::default(),
            drawn: false,
            scene: Default::default(),
            stream_fade: StreamFade::default(),
            fade_frame: None,
            render_fallback: Arc::new(AtomicBool::new(parsed_document.fallback)),
        }
    }

    pub(super) fn mark_render_fallback(&self) {
        self.render_fallback.store(true, Ordering::Relaxed);
    }

    pub(crate) fn set_scene(&mut self, epoch: &crate::motion::Epoch) {
        self.scene = crate::motion::InScene::new(epoch);
    }

    fn enter_scene(&mut self) {
        if self.scene.entered() {
            self.drawn = false;
            self.stream_fade.clear();
            self.fade_frame = None;
        }
    }

    pub fn push_str(&mut self, text: &str, cx: &mut ModelCx<Self>) {
        if text.is_empty() {
            return;
        }
        let shown = self.text.len();
        self.text.push_str(&std::mem::take(&mut self.held));
        self.text.push_str(text);
        if self.streaming {
            let whole = super::directive::unfinished_from(&self.text).max(shown);
            self.held = self.text.split_off(whole);
        }
        if self.text.len() > shown {
            self.reparse_append(cx);
        }
    }

    pub fn set_streaming(&mut self, streaming: bool, cx: &mut ModelCx<Self>) {
        if self.streaming == streaming {
            return;
        }
        self.streaming = streaming;
        if !streaming && !self.held.is_empty() {
            self.text.push_str(&std::mem::take(&mut self.held));
            self.reparse_append(cx);
        }
        cx.changed();
    }

    pub fn set_text(&mut self, text: &str, cx: &mut ModelCx<Self>) {
        if self.text == text {
            return;
        }
        self.math_sources.clear();
        self.diagram_sources.clear();
        self.diagrams = mermaid::Diagrams::default();
        self.pages.clear();
        self.page_resizes.clear();
        self.held.clear();
        self.text.clear();
        self.text.push_str(text);
        self.reparse_reset(cx);
    }

    pub fn rendered_text(&self) -> String {
        with_trailing_newline(self.parsed.text())
    }

    pub fn set_selectable(&mut self, selectable: bool, cx: &mut ModelCx<Self>) {
        if selectable == self.selection.is_some() {
            return;
        }
        self.selection = selectable.then(|| Membership {
            document: super::selection::own_document(cx.owner().downgrade(), cx),
            entry: 0,
        });
        self.owns_selection = selectable;
        self.own_selection_focus_out = None;
        cx.changed();
    }

    pub(super) fn clear_own_selection_on_focus_out(
        &mut self,
        window: &mut Surface,
        cx: &mut crate::session::ClientUi,
    ) {
        if !self.wants_focus_out_watch() {
            return;
        }
        let Some(document) = self.own_document() else {
            return;
        };
        let focus = self.focus_handle.clone();
        self.own_selection_focus_out =
            Some(
                window.on_focus_out(&self.focus_handle, cx, move |_, _, cx| {
                    let focus = focus.clone();
                    let document = document.clone();
                    cx.after_requests(move |window, cx| {
                        if !focus.contains_focused(window, cx) {
                            document.update(cx, |document, cx| document.clear(cx));
                        }
                    });
                }),
            );
    }

    pub(super) fn wants_focus_out_watch(&self) -> bool {
        self.own_selection_focus_out.is_none() && self.owns_selection && self.selection.is_some()
    }

    pub(crate) fn is_selection_entry(
        &self,
        document: &crate::session::Model<SelectionDocument>,
        entry: u64,
    ) -> bool {
        self.selection
            .as_ref()
            .is_some_and(|m| m.document == *document && m.entry == entry)
    }

    pub fn set_selection_entry(
        &mut self,
        document: &crate::session::Model<SelectionDocument>,
        entry: u64,
        cx: &mut ModelCx<Self>,
    ) {
        if self.is_selection_entry(document, entry) {
            return;
        }
        self.selection = Some(Membership {
            document: document.clone(),
            entry,
        });
        self.owns_selection = false;
        self.own_selection_focus_out = None;
        cx.changed();
    }

    pub(crate) fn set_highlighted_span(
        &mut self,
        span: Option<Range<usize>>,
        cx: &mut ModelCx<Self>,
    ) {
        if self.highlighted_span == span {
            return;
        }
        self.highlighted_span = span;
        self.resolve_highlight();
        cx.changed();
    }

    fn resolve_highlight(&mut self) {
        self.highlighted = self
            .highlighted_span
            .as_ref()
            .and_then(|span| self.parsed.visible_text().span_positions(span));
    }

    pub(super) fn highlighted_range(&self, origin: &RunOrigin, len: usize) -> Option<Range<usize>> {
        let (start, end) = self.highlighted.as_ref()?;
        span_in_run(start, end, origin, len)
    }

    pub(crate) fn highlight_top(&self) -> Option<f32> {
        let (start, _) = self.highlighted.as_ref()?;
        let item = render::item_at(&self.items, &start.path, start.line);
        Some(self.item_heights.borrow().top_of(item))
    }

    pub(super) fn own_document(&self) -> Option<crate::session::Model<SelectionDocument>> {
        self.owns_selection
            .then(|| self.selection.as_ref().map(|m| m.document.clone()))
            .flatten()
    }

    pub(crate) fn parsed_root(&self) -> Rc<BlockNode> {
        self.parsed.clone()
    }

    pub fn set_compact_headings(&mut self, compact: bool, cx: &mut ModelCx<Self>) {
        if self.compact_headings == compact {
            return;
        }
        self.compact_headings = compact;
        cx.changed();
    }

    pub fn set_base_dir(&mut self, base_dir: Option<PathBuf>, cx: &mut ModelCx<Self>) {
        if self.base_dir == base_dir {
            return;
        }
        self.base_dir = base_dir;
        cx.changed();
    }

    pub(crate) fn set_image_host(&mut self, host: crate::store::ImageHost, cx: &mut ModelCx<Self>) {
        if self.image_host != host {
            self.image_host = host;
            cx.changed();
        }
    }

    pub fn set_image_resolver(&mut self, resolver: Option<ImageResolver>, cx: &mut ModelCx<Self>) {
        self.image_resolver = resolver;
        cx.changed();
    }

    pub(super) fn base_dir(&self) -> Option<&Path> {
        self.base_dir.as_deref()
    }

    pub(super) fn resolve_link(&self, url: &str, cx: &ClientUi) -> LinkTarget {
        let elsewhere = crate::store::images::HostImages::link(self.image_host, cx)
            .is_some_and(|link| link.is_remote());
        let home = self
            .conversation(cx)
            .and_then(|store| crate::address::machine_of(&store, cx));
        super::link_target::resolve_link(url, self.base_dir(), elsewhere)
            .written_from(home.as_deref())
    }

    pub(super) fn conversation(
        &self,
        cx: &ClientUi,
    ) -> Option<Model<crate::store::WorkspaceStore>> {
        crate::address::conversation_of(self.image_host, cx)
    }

    pub(super) fn open_link(
        view: &Model<Self>,
        url: &str,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) {
        let state = view.read(cx);
        let (target, host) = (state.resolve_link(url, cx), state.image_host);
        let conversation = state.conversation(cx);
        target.open(host, conversation.as_ref(), window, cx);
    }

    pub(super) fn image_source(&self, uri: &std::sync::Arc<str>) -> crate::scene::PictureSource {
        self.resolve_image(uri, |path| {
            crate::store::image_preview(
                self.image_host,
                path,
                crate::store::MAX_PREVIEW_PIXELS as f32,
                false,
            )
        })
    }

    pub(super) fn opened_image_source(
        &self,
        uri: &std::sync::Arc<str>,
    ) -> crate::image_viewer::ViewerSource {
        self.resolve_image(uri, |path| {
            crate::image_viewer::ViewerSource::original(
                self.image_host,
                tcode_protocol::OriginalTarget::File { path },
                self.image_source(uri),
            )
        })
    }

    fn resolve_image<T: From<crate::store::images::RemoteImage>>(
        &self,
        uri: &std::sync::Arc<str>,
        host_file: impl FnOnce(PathBuf) -> T,
    ) -> T {
        if let Some(source) = self
            .image_resolver
            .as_ref()
            .and_then(|resolver| (resolver.source)(uri.as_ref()))
        {
            return source.into();
        }
        let path = PathBuf::from(uri.as_ref());
        if path.is_absolute() {
            return host_file(path);
        }
        if let Ok(url) = url::Url::parse(uri.as_ref()) {
            if url.scheme() == "file"
                && let Ok(path) = percent_encoding::percent_decode_str(url.path()).decode_utf8()
            {
                let path = match url.host_str() {
                    Some(host) => format!("//{host}{path}"),
                    None => path.into_owned(),
                };
                let path = path
                    .strip_prefix('/')
                    .filter(|path| path.as_bytes().get(1) == Some(&b':'))
                    .unwrap_or(&path);
                return host_file(PathBuf::from(path));
            }
            return crate::store::remote_image(uri.clone()).into();
        }
        let resolved = match self.base_dir() {
            Some(base_dir) => base_dir.join(&path),
            None => path,
        };
        let resolved = if !resolved.exists()
            && let Ok(decoded) = percent_encoding::percent_decode_str(uri.as_ref()).decode_utf8()
            && decoded.as_ref() != uri.as_ref()
        {
            let decoded = PathBuf::from(decoded.into_owned());
            match self.base_dir() {
                Some(base_dir) => base_dir.join(decoded),
                None => decoded,
            }
        } else {
            resolved
        };
        host_file(resolved)
    }

    pub(super) fn glide(&self, path: &str) -> crate::motion::GlideState {
        self.glides
            .borrow_mut()
            .entry(path.to_string())
            .or_default()
            .clone()
    }

    pub(super) fn code_scroll(&self, path: &str) -> CodeScroll {
        self.code_scrolls
            .borrow_mut()
            .entry(path.to_string())
            .or_default()
            .clone()
    }

    pub(super) fn motion(&self) -> crate::motion::owned::Owned {
        self.motion.clone()
    }

    pub(super) fn image_layout(&self, path: &str) -> (usize, Option<Size>) {
        (self.layout_revision, self.image_sizes.get(path).copied())
    }

    pub(super) fn image_resized(
        &mut self,
        path: String,
        revision: usize,
        size: Size,
        cx: &mut ModelCx<Self>,
    ) {
        if revision != self.layout_revision {
            return;
        }
        let items = self.items_of(&path);
        if self
            .image_sizes
            .insert(path, size)
            .is_none_or(|old| old == size)
        {
            return;
        }
        self.remeasure(items, cx);
    }

    pub(super) fn set_math_source(&mut self, path: &str, source: bool, cx: &mut ModelCx<Self>) {
        if let Some(membership) = &self.selection {
            membership
                .document
                .update(cx, |document, cx| document.clear(cx));
        }
        self.layout_revision = self.layout_revision.wrapping_add(1);
        if source {
            self.math_sources.insert(path.into());
        } else {
            self.math_sources.remove(path);
        }
        let items = self.items_of(path);
        self.remeasure(items, cx);
    }

    fn items_of(&self, path: &str) -> Range<usize> {
        let Some(block) = render::root_block_of(path) else {
            return 0..self.items.len();
        };
        self.items.partition_point(|item| item.block < block)
            ..self.items.partition_point(|item| item.block <= block)
    }

    pub(super) fn set_diagram_source(&mut self, path: &str, source: bool, cx: &mut ModelCx<Self>) {
        let showing_source = self.diagram_sources.contains(path);
        if showing_source == source {
            return;
        }
        if let Some(membership) = &self.selection {
            membership
                .document
                .update(cx, |document, cx| document.clear(cx));
        }
        self.diagrams
            .toggle(path, showing_source, cx.clock().now(), cx.reduce_motion());
        if source {
            self.diagram_sources.insert(path.into());
        } else {
            self.diagram_sources.remove(path);
        }
        let items = self.items_of(path);
        self.remeasure(items, cx);
    }

    pub(super) fn remeasure_all(&mut self, cx: &mut ModelCx<Self>) {
        self.remeasure(0..self.items.len(), cx);
    }

    fn remeasure(&mut self, items: Range<usize>, cx: &mut ModelCx<Self>) {
        self.item_heights.borrow_mut().invalidate(items.clone());
        cx.changed();
    }

    pub(super) fn copy_code(&mut self, path: String, code: String, cx: &mut ModelCx<Self>) {
        cx.copy_text(code);
        self.copied.mark(path, |state| &mut state.copied, cx);
    }

    pub(super) fn set_pending_context(
        &mut self,
        pending_context: Option<PendingContextTarget>,
        cx: &mut ModelCx<Self>,
    ) {
        if self.pending_context == pending_context {
            return;
        }
        self.pending_context = pending_context;
        cx.changed();
    }

    fn reparse_append(&mut self, cx: &mut ModelCx<Self>) {
        let mut reparse_start = self.incremental_reparse_start();
        let mut parsed_document = super::parse::parse_document(&self.text[reparse_start..]);
        if reparse_start > 0 && parsed_document.defines_links {
            reparse_start = 0;
            parsed_document = super::parse::parse_document(&self.text);
        }
        if reparse_start == 0 {
            self.defines_links = parsed_document.defines_links;
        }
        if parsed_document.fallback {
            self.render_fallback.store(true, Ordering::Relaxed);
        }

        let BlockNode::Root {
            children: mut old_blocks,
        } = Rc::unwrap_or_clone(std::mem::replace(
            &mut self.parsed,
            Rc::new(BlockNode::Unknown),
        ))
        else {
            unreachable!("parsed markdown document must have a root")
        };
        let BlockNode::Root {
            children: tail_children,
        } = parsed_document.root
        else {
            unreachable!("parsed markdown tail must have a root")
        };
        let old_block_count = old_blocks.len();
        let (blocks, unchanged, old_suffix) = if reparse_start == 0 {
            let unchanged = old_blocks
                .iter()
                .zip(&tail_children)
                .take_while(|(old, new)| old == new)
                .count()
                .min(old_block_count.saturating_sub(1));
            self.root_block_starts = parsed_document.root_starts;
            let old_suffix = old_blocks.split_off(unchanged);
            let mut blocks = old_blocks;
            blocks.extend(tail_children.into_iter().skip(unchanged));
            (blocks, unchanged, old_suffix)
        } else {
            let old_prefix_count = old_blocks.len() - 1;
            let old_suffix = old_blocks.split_off(old_prefix_count);
            let mut blocks = old_blocks;
            blocks.extend(tail_children);

            self.root_block_starts =
                match (self.root_block_starts.take(), parsed_document.root_starts) {
                    (Some(mut prefix), Some(mut tail)) => {
                        prefix.truncate(old_prefix_count);
                        tail.iter_mut().for_each(|start| *start += reparse_start);
                        prefix.extend(tail);
                        Some(prefix)
                    }
                    _ => None,
                };
            (blocks, old_prefix_count, old_suffix)
        };

        for (old, new) in old_suffix.iter().zip(&blocks[unchanged..]) {
            new.reuse_highlights(old);
        }
        self.enter_scene();
        self.last_append_burst = if self.drawn && self.streaming {
            self.stream_fade.record(
                &old_suffix,
                &blocks[unchanged..],
                unchanged,
                cx.clock().now(),
            )
        } else {
            self.stream_fade.clear();
            self.drawn
        };

        let first_changed = self.items.partition_point(|item| item.block < unchanged);
        let mut items = self.items[..first_changed].to_vec();
        render::push_root_items(&blocks[unchanged..], unchanged, &mut items);
        let kept = self.items[first_changed..]
            .iter()
            .zip(&items[first_changed..])
            .take_while(|(old, new)| {
                old == new
                    && render::item_renders_alike(
                        &old_suffix[old.block - unchanged],
                        old.block + 1 == old_block_count,
                        &blocks[new.block],
                        new.block + 1 == blocks.len(),
                        new,
                    )
            })
            .count();
        let invalid = first_changed + kept;
        let old_item_count = self.items.len();
        self.parsed = Rc::new(BlockNode::Root { children: blocks });
        self.resolve_highlight();
        self.items = items.into();
        self.layout_revision = self.layout_revision.wrapping_add(1);

        if invalid < old_item_count || invalid < self.items.len() {
            self.item_heights
                .borrow_mut()
                .splice(invalid, self.items.len());
        }
        cx.changed();
    }

    fn incremental_reparse_start(&self) -> usize {
        if self.defines_links {
            return 0;
        }
        let block_count = match &*self.parsed {
            BlockNode::Root { children } => children.len(),
            _ => 1,
        };
        self.root_block_starts
            .as_ref()
            .filter(|starts| starts.len() == block_count)
            .and_then(|starts| starts.last().copied())
            .unwrap_or(0)
    }

    fn reparse_reset(&mut self, cx: &mut ModelCx<Self>) {
        self.stream_fade.clear();
        self.image_sizes.clear();
        self.glides.borrow_mut().clear();
        self.code_scrolls.borrow_mut().clear();
        let parsed_document = super::parse::parse_document(&self.text);
        self.items = root_items(&parsed_document.root);
        self.parsed = Rc::new(parsed_document.root);
        self.resolve_highlight();
        self.root_block_starts = parsed_document.root_starts;
        self.defines_links = parsed_document.defines_links;
        self.layout_revision = self.layout_revision.wrapping_add(1);
        self.item_heights.borrow_mut().reset(self.items.len());
        self.render_fallback
            .store(parsed_document.fallback, Ordering::Relaxed);
        cx.changed();
    }

    pub(crate) fn drawing_first_diagrams(&self) -> bool {
        self.diagrams.opening()
    }

    pub(super) fn is_selectable(&self) -> bool {
        self.selection.is_some()
    }

    pub(super) fn selected_range(
        &self,
        origin: &RunOrigin,
        len: usize,
        cx: &crate::session::ClientUi,
    ) -> Option<Range<usize>> {
        self.selection.as_ref()?.selected_range(origin, len, cx)
    }

    pub(super) fn fades(&self, origin: &RunOrigin, len: usize) -> Fades {
        self.fade_frame.as_ref().map_or_else(Vec::new, |frame| {
            frame.run(&origin.path, origin.line, origin.base, len)
        })
    }

    pub(crate) fn revealing(&self) -> bool {
        !self.stream_fade.is_empty() || self.fade_frame.is_some()
    }

    pub(crate) fn settle(&mut self, cx: &mut ModelCx<Self>) {
        self.stream_fade.clear();
        self.fade_frame = None;
        cx.changed();
    }

    pub(crate) fn unrevealed(&self, now: Instant) -> Option<(f32, Instant)> {
        let drains_at = self.stream_fade.drains_at().filter(|at| *at > now)?;
        Some((self.measure_unrevealed(), drains_at))
    }

    fn measure_unrevealed(&self) -> f32 {
        self.fade_frame
            .as_ref()
            .and_then(|frame| frame.frontier())
            .map_or(0., |(path, line, offset)| {
                let heights = self.item_heights.borrow();
                let runs = self.runs.borrow();
                let painted = runs
                    .iter()
                    .filter(|run| *run.origin.path == *path && run.origin.line == line)
                    .filter(|run| {
                        (run.origin.base..=run.origin.base + run.text.len()).contains(&offset)
                    })
                    .find_map(|run| {
                        Some(
                            run.layout
                                .text()?
                                .caret(fuju::TextHit {
                                    offset: run.at + offset - run.origin.base,
                                    ..Default::default()
                                })
                                .bottom()
                                - self.bounds.y,
                        )
                    });
                let item = render::item_at(&self.items, path, line);
                let bottom = painted.unwrap_or_else(|| {
                    let whole = render::draws_no_text(&self.parsed, &self.items[item]);
                    heights.top_of(item + usize::from(whole))
                });
                (heights.total() - bottom).max(0.)
            })
    }

    fn place(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }
}

fn with_trailing_newline(mut text: String) -> String {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text
}

fn root_items(root: &BlockNode) -> Rc<[RootItem]> {
    let mut items = Vec::new();
    if let BlockNode::Root { children } = root {
        render::push_root_items(children, 0, &mut items);
    }
    items.into()
}

impl Component for MarkdownState {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        self.enter_scene();
        let first_draw = !self.drawn;
        self.drawn = true;
        let root = self.parsed.clone();
        let diagrams = self.diagrams.sync(
            &root,
            &mermaid::Env {
                streaming: self.streaming,
                dark: cx.theme().mode.is_dark(),
                now: cx.clock().now(),
                still: first_draw || cx.reduce_motion(),
                burst: self.last_append_burst,
                sources: &self.diagram_sources,
            },
            cx,
        );
        for path in diagrams.remeasure {
            let items = self.items_of(&path);
            self.item_heights.borrow_mut().invalidate(items.clone());
        }
        let now = cx.clock().now();
        let gliding: Vec<String> = self
            .glides
            .borrow()
            .iter()
            .filter(|(_, glide)| glide.moving(now))
            .map(|(path, _)| path.clone())
            .collect();
        for path in &gliding {
            let items = self.items_of(path);
            self.item_heights.borrow_mut().invalidate(items.clone());
        }
        if diagrams.moving || !gliding.is_empty() {
            window.request_animation_frame();
        }
        self.fade_frame = self.stream_fade.frame(cx.clock().now(), cx.reduce_motion());
        if self.fade_frame.is_some() {
            window.request_animation_frame();
        }
        let state = cx.owner();
        if self.render_fallback.load(Ordering::Relaxed) {
            return self.render_plain_fallback(&state, cx);
        }
        let rendered = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            render::render_root(
                self.parsed.clone(),
                self.items.clone(),
                self.item_heights.clone(),
                &state,
                window,
                cx,
            )
        })) {
            Ok(element) => element,
            Err(_) => {
                log::error!("markdown render panicked; falling back to plain text");
                self.render_fallback.store(true, Ordering::Relaxed);
                return self.render_plain_fallback(&state, cx);
            }
        };
        vstack()
            .fill_width()
            .on_layout(move |bounds, _, cx| {
                state.update(cx, |state, _| state.place(bounds));
            })
            .child(rendered)
            .widget()
    }
}

impl MarkdownState {
    fn render_plain_fallback(
        &self,
        state: &crate::session::Model<Self>,
        cx: &crate::session::ClientUi,
    ) -> crate::scene::Widget {
        let state = state.clone();
        kids!(
            vstack().fill_width().gap(4.0),
            crate::typography::secondary(tr!("markdown.render_fallback"), false, cx,),
            block()
                .fill_width()
                .whitespace_normal()
                .child(self.text.clone())
        )
        .on_layout(move |bounds, _, cx| {
            state.update(cx, |state, _| state.place(bounds));
        })
        .widget()
    }
}

#[cfg(test)]
mod tests {
    use crate::scene::{Component, IntoWidget, block};
    use crate::session::{Model, ModelCx, Surface};
    use crate::test_frames::Driver;

    use super::*;

    struct SelectAllRoot {
        markdown: Model<MarkdownState>,
    }

    impl SelectAllRoot {
        fn new(text: &str, cx: &mut ModelCx<Self>) -> Self {
            let text = text.to_string();
            Self {
                markdown: cx.model(|cx| MarkdownState::new(&text, cx)),
            }
        }
    }

    impl Component for SelectAllRoot {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            block()
                .width(400.)
                .child(super::super::MarkdownView::new(&self.markdown).selectable(true))
        }
    }

    #[test]
    fn streamed_appends_match_full_parse() {
        let cx = &mut crate::test_frames::Driver::new();
        cx.with_client(crate::test_client::init);
        cx.with_client(super::super::init);
        let documents = [
            "plain paragraph\ncontinued line\n\n# atx heading\n\nSetext heading\n===\n",
            "- outer\n  - nested one\n  - nested two\n\n1. ordered\n   1. nested ordered\n\n> quoted\n>\n> - with a list\n",
            "````text\na literal ``` inside the longer fence\n````\n\n```rust\nfn main() {}\n```\n",
            "before\n\n```rust\nlet unfinished = true;\n",
            "| left | center | right |\n| :--- | :---: | ---: |\n| a | b | c |\n",
            "An earlier [reference] is resolved later.\n\n[reference]: https://example.com \"title\"\n",
            "An earlier [reference].\n\n[reference]: https://example.com\n\nTail grows",
            "An earlier [reference] is defined in a quote.\n\n> [reference]: https://example.com\n",
            "```python\ndef f(x) -> list[str]:\n    return x\n```\n\nA [label] after code.\n\nMore.\n",
            "A [gone] link.\n\n[gone]: /url \"title\" stops being a definition\n",
        ];

        for document in documents {
            let expected = cx.with_client(|cx| cx.model(|cx| MarkdownState::new(document, cx)));
            let expected_tree = expected.read_with(cx, |state, _| state.parsed.clone());
            for chunk_size in [1, 7, 64] {
                let streamed = cx.with_client(|cx| cx.model(|cx| MarkdownState::new("", cx)));
                for chunk in document.as_bytes().chunks(chunk_size) {
                    let chunk = std::str::from_utf8(chunk).expect("test corpus is ASCII");
                    streamed.update(cx, |state, cx| state.push_str(chunk, cx));
                }
                streamed.read_with(cx, |state, _| {
                    assert_eq!(
                        state.parsed, expected_tree,
                        "{document:?}, chunk size {chunk_size}"
                    );
                    if document.contains("[reference]") {
                        let BlockNode::Root { children } = state.parsed.as_ref() else {
                            panic!("root")
                        };
                        let BlockNode::Paragraph(paragraph) = &children[0] else {
                            panic!("paragraph")
                        };
                        let urls = paragraph
                            .children
                            .iter()
                            .flat_map(|inline| &inline.marks)
                            .filter_map(|(_, mark)| {
                                mark.link.as_ref().map(|link| link.url.as_str())
                            })
                            .collect::<Vec<_>>();
                        assert_eq!(urls, ["https://example.com"], "chunk size {chunk_size}");
                    }
                });
            }
        }
    }

    fn drag(
        view: &Model<SelectAllRoot>,
        start: fuju::Point,
        end: fuju::Point,
        cx: &mut Driver,
    ) -> String {
        use crate::scene::PointerButton;
        use fuju::Modifiers;
        cx.press(start, PointerButton::Primary, Modifiers::default());
        crate::test_frames::draw(cx);
        cx.move_to(end, Modifiers::default());
        crate::test_frames::draw(cx);
        cx.release(end, PointerButton::Primary, Modifiers::default());
        crate::test_frames::draw(cx);
        view.read_with(cx, |root, cx| {
            let state = root.markdown.read(cx);
            let document = &state.selection.as_ref().unwrap().document;
            document.read(cx).selected_text(cx)
        })
    }

    fn open<'a>(text: &str, cx: &'a mut Driver) -> (Model<SelectAllRoot>, &'a mut Driver) {
        cx.with_client(crate::test_client::init);
        cx.with_client(super::super::init);
        let text = text.to_string();
        let (view, cx) = cx.mount(|_, cx| SelectAllRoot::new(&text, cx));
        crate::test_frames::draw(cx);
        (view, cx)
    }

    #[test]
    fn a_drag_through_a_table_takes_each_cell_whole_before_the_next() {
        let cx = &mut crate::test_frames::Driver::new();

        let (view, cx) = open(
            "| name | value |\n| --- | --- |\n\
             | a long first cell whose words wrap over several rows of the table, \
             because the window is far narrower than it | x |",
            cx,
        );
        let first = cx.bounds("markdown-table-cell-content-1-0").unwrap();
        let second = cx.bounds("markdown-table-cell-content-1-1").unwrap();
        let start = fuju::Point::new(first.x + 1., first.y + 4.);
        let end = fuju::Point::new(second.right() - 1., second.y + 4.);
        assert_eq!(
            drag(&view, start, end, cx),
            "a long first cell whose words wrap over several rows of the table, because the \
             window is far narrower than it\tx"
        );
    }
}
