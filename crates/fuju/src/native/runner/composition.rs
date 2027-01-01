//! Native surfaces between ordinary drawing commands. The UI tree owns the
//! factory. The window owns the client, its native handle and the transparent
//! foreground above it, in that destruction order.
use super::{Renderer, Window};
use crate::{App, Color, Draw, NodeId, PaintTarget, Point, Rect, Scene, View, ui::Node};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{collections::HashMap, rc::Rc, sync::Arc};

#[cfg(target_vendor = "apple")]
use crate::apple::composition as platform;
#[cfg(target_os = "linux")]
use crate::gpu::composition as platform;
#[cfg(target_os = "windows")]
use crate::win::composition as platform;

/// The native object remains usable until the returned client is dropped.
/// Keep platform resources on the window thread. Do not destroy the supplied
/// surface or change its parent.
pub struct LayerTarget<'a> {
    pub window: &'a Window,
    /// Child wl_surface with an empty input region. Supply a buffer for only
    /// the visible portion and size it to fit the logical viewport.
    #[cfg(target_os = "linux")]
    pub surface: raw_window_handle::WindowHandle<'a>,
    /// A clipped, positioned child visual for the full content rectangle.
    #[cfg(target_os = "windows")]
    pub visual: &'a windows::Win32::Graphics::DirectComposition::IDCompositionVisual,
    /// A borrowed CALayer in full content coordinates, with a top-left origin.
    #[cfg(target_vendor = "apple")]
    pub layer: std::ptr::NonNull<std::ffi::c_void>,
}

/// Test the window system before building the branch that hosts native content.
/// On Linux this requires Wayland. Device initialization can still fail.
pub fn supported(window: &Window) -> bool {
    match window.window_handle().map(|h| h.as_raw()) {
        #[cfg(target_os = "linux")]
        Ok(RawWindowHandle::Wayland(_)) => true,
        #[cfg(target_os = "windows")]
        Ok(RawWindowHandle::Win32(_)) => true,
        #[cfg(target_vendor = "apple")]
        Ok(RawWindowHandle::AppKit(_) | RawWindowHandle::UiKit(_)) => true,
        _ => false,
    }
}

/// One rectangle in physical pixels. Opposite edges are rounded independently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}
impl PixelRect {
    fn new(rect: Rect, scale: f32) -> Self {
        let edge = |v: f32| (v * scale).round() as i32;
        let x = edge(rect.x);
        let y = edge(rect.y);
        Self {
            x,
            y,
            width: edge(rect.right()).saturating_sub(x).max(0) as u32,
            height: edge(rect.bottom()).saturating_sub(y).max(0) as u32,
        }
    }
}

/// Geometry in logical window coordinates, including ancestor scrolling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayerPlacement {
    pub bounds: Rect,
    pub viewport: Rect,
    pub scale: f32,
    pub enabled: bool,
    pub focused: bool,
}
impl LayerPlacement {
    /// The complete document rectangle, even when partially clipped.
    pub fn pixels(self) -> PixelRect {
        PixelRect::new(self.bounds, self.scale)
    }
    /// Visible pixels relative to the document's top left.
    pub fn crop(self) -> PixelRect {
        let mut r = PixelRect::new(self.viewport, self.scale);
        let full = self.pixels();
        r.x = r.x.saturating_sub(full.x);
        r.y = r.y.saturating_sub(full.y);
        r
    }
}

/// Drop the client to disconnect its native drawing or release an imported
/// surface. Input is routed to the owning view through ordinary UI events.
pub trait LayerClient: 'static {
    fn window_moved(&mut self) {}

    /// Called on attachment and when the placement changes. None hides the
    /// surface temporarily, preserving the client and its content.
    fn place(&mut self, placement: Option<LayerPlacement>) -> Result<(), String>;
}
impl<F: FnMut(Option<LayerPlacement>) -> Result<(), String> + 'static> LayerClient for F {
    fn place(&mut self, placement: Option<LayerPlacement>) -> Result<(), String> {
        self(placement)
    }
}

pub(crate) type Factory = Rc<dyn Fn(LayerTarget<'_>) -> Result<Box<dyn LayerClient>, String>>;

impl View<'_> {
    /// Mount external content above the view's background and below its
    /// children and foreground. The factory runs outside any tree borrow,
    /// once per attachment. Keep a replacement factory available for a new
    /// device. Send callbacks through an inbox owned by the mounted scope.
    pub fn native_layer<C: LayerClient>(
        self,
        create: impl Fn(LayerTarget<'_>) -> Result<C, String> + 'static,
    ) -> Self {
        self.tree.borrow_mut().nodes[self.id].native_layer =
            Some(Rc::new(move |target| Ok(Box::new(create(target)?))));
        self
    }
}

/// External surfaces cannot reproduce a partial alpha, a rotation or a clip
/// with a cut-out. Never let a client paint outside the visible area.
pub(crate) fn visible(n: &Node, scale: f32) -> bool {
    let r = n.viewport;
    let px = PixelRect::new(r, scale);
    n.effective_opacity == 1.
        && n.world.a > 0.
        && n.world.d > 0.
        && n.world.b == 0.
        && n.world.c == 0.
        && px.width > 0
        && px.height > 0
        && n.clips.iter().all(|shape| {
            let x = r.right().next_down();
            let y = r.bottom().next_down();
            [
                r.origin(),
                Point::new(x, r.y),
                Point::new(r.x, y),
                Point::new(x, y),
            ]
            .into_iter()
            .all(|p| shape.contains(p))
        })
}

struct Segment {
    id: NodeId,
    above: Scene,
}

/// Split at the exact position of each layer, including a node that paints
/// nothing. Children, foreground and popups retain their normal draw order.
struct Plan<'a> {
    base: &'a mut Scene,
    segments: &'a mut Vec<Segment>,
    next: usize,
}
impl PaintTarget for Plan<'_> {
    fn begin(&mut self, clear: Color) {
        self.base.begin(clear);
        self.next = 0;
    }
    fn draw(&mut self, item: &Draw) {
        if self.next == 0 {
            self.base.draw(item)
        } else {
            self.segments[self.next - 1].above.draw(item)
        }
    }
    fn native_layer(&mut self, id: NodeId) {
        if self.segments.len() == self.next {
            self.segments.push(Segment {
                id,
                above: Scene::default(),
            })
        }
        let seg = &mut self.segments[self.next];
        seg.id = id;
        seg.above.begin(Color::TRANSPARENT);
        self.next += 1;
    }
    fn end(&mut self) {
        self.segments.truncate(self.next);
    }
}

struct Mount {
    client: Box<dyn LayerClient>,
    layer: platform::Layer,
    placement: Option<LayerPlacement>,
}

#[derive(Default)]
pub(super) struct Stack {
    mounted: HashMap<NodeId, Mount>,
    platform: Option<platform::Platform>,
    segments: Vec<Segment>,
    order: Vec<NodeId>,
}

impl Stack {
    pub(super) fn window_moved(&mut self) {
        for mount in self.mounted.values_mut() {
            mount.client.window_moved();
        }
    }

    #[cfg(target_os = "windows")]
    pub(super) fn removed(&self) -> bool {
        self.platform
            .as_ref()
            .is_some_and(|platform| platform.removed())
    }

    pub(super) fn paint(
        &mut self,
        app: &mut App,
        window: &Arc<Window>,
        renderer: &mut Renderer,
        base: &mut Scene,
    ) -> Result<(), String> {
        app.paint_current(&mut Plan {
            base,
            segments: &mut self.segments,
            next: 0,
        });
        if self.mounted.is_empty() && self.segments.is_empty() {
            return Ok(());
        }
        if self.platform.is_none() {
            self.platform = Some(platform::Platform::new(window, renderer)?);
        }
        let platform = self.platform.as_mut().unwrap();
        // Release the tree before disconnecting clients. A platform destructor
        // can enter a native message loop.
        self.mounted
            .retain(|id, _| app.tree.borrow().nodes.contains_key(*id));
        for (id, mount) in &mut self.mounted {
            if mount.placement.is_some() && !self.segments.iter().any(|seg| seg.id == *id) {
                mount.client.place(None)?;
                mount.layer.place(platform, None)?;
                mount.placement = None;
            }
        }
        let mut reorder = self.order.len() != self.segments.len();
        for (index, seg) in self.segments.iter().enumerate() {
            let id = seg.id;
            let placement = {
                let tree = app.tree.borrow();
                let n = &tree.nodes[id];
                LayerPlacement {
                    bounds: n.bounds,
                    viewport: n.viewport,
                    scale: app.scale(),
                    enabled: n.effective_enabled,
                    focused: app.focused() == Some(id),
                }
            };
            let mount = match self.mounted.entry(id) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let factory = app.tree.borrow().nodes[id].native_layer.clone().unwrap();
                    let layer = platform.create()?;
                    let client = factory(layer.target(window)?)?;
                    entry.insert(Mount {
                        client,
                        layer,
                        placement: None,
                    })
                }
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            };
            if mount.placement != Some(placement) {
                mount.layer.place(platform, Some(placement))?;
                mount.client.place(Some(placement))?;
                mount.placement = Some(placement);
            }
            reorder |= self.order.get(index) != Some(&id);
            reorder |=
                mount
                    .layer
                    .foreground(platform, renderer, &seg.above, app.size(), app.scale())?;
        }
        if reorder {
            self.order.clear();
            self.order.extend(self.segments.iter().map(|seg| seg.id));
        }
        platform.finish(self.order.iter().map(|id| &self.mounted[id].layer), reorder)?;
        if self.mounted.is_empty() {
            self.platform = None;
        }
        Ok(())
    }
}

#[test]
fn empty_layers_split_the_frame_and_hidden_layers_leave_no_plane() {
    fn mount(_: LayerTarget<'_>) -> Result<impl LayerClient + use<>, String> {
        Ok(|_| Err("A secondary consumer must not attach the client".to_string()))
    }
    let mut active = None;
    let mut app = App::new(|ui| {
        let show = ui.state(true);
        active = Some(show);
        ui.column(|ui| {
            ui.spacer()
                .size(50., 10.)
                .background(Color::WHITE)
                .test_id("base");
            ui.column(|ui| {
                ui.spacer()
                    .size(10., 10.)
                    .background(Color::BLACK)
                    .test_id("badge");
            })
            .size(50., 10.)
            .native_layer(mount)
            .visible(show)
            .test_id("page");
            ui.spacer()
                .size(50., 10.)
                .native_layer(mount)
                .test_id("cover");
            ui.spacer()
                .size(50., 10.)
                .background(Color::WHITE)
                .test_id("end");
        });
    });
    let mut base = Scene::default();
    let mut segments = Vec::new();
    for show in [true, false, true] {
        app.update(|cx| {
            active.unwrap().set(cx, show);
        });
        app.paint_snapshot(&mut Plan {
            base: &mut base,
            segments: &mut segments,
            next: 0,
        });
        assert_eq!(base.items.len(), 1);
        assert_eq!(base.items[0].node, app.find("base").unwrap());
        assert_eq!(segments.len(), if show { 2 } else { 1 });
        if show {
            assert_eq!(segments[0].id, app.find("page").unwrap());
            assert_eq!(segments[0].above.items[0].node, app.find("badge").unwrap());
        }
        let last = segments.last().unwrap();
        assert_eq!(last.id, app.find("cover").unwrap());
        assert_eq!(last.above.clear, Color::TRANSPARENT);
        assert_eq!(last.above.items[0].node, app.find("end").unwrap());
        let all = base
            .items
            .iter()
            .chain(segments.iter().flat_map(|s| &s.above.items));
        assert!(all.eq(&app.snapshot().items));
    }
}
