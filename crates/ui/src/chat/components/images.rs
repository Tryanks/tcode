use crate::motion::STEP;
use crate::ui_prelude::*;
use std::path::{Path, PathBuf};

use agent::ItemContent;

use crate::scene::ImageFit;
use fuju::Role;
use tcode_core::session::{EntryContent, TimelineEntry};

use crate::store::ImageHost;
use crate::widgets::menu::{ContextMenuExt as _, CopyText};

pub(crate) fn image_tiles(
    host: ImageHost,
    entries: &[&TimelineEntry],
    cwd: &Path,
    session_id: &str,
    motion: &crate::motion::owned::Owned,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let tiles: Vec<(SmolStr, Tile)> = entries
        .iter()
        .flat_map(|entry| {
            let EntryContent::Item(item) = &entry.content else {
                unreachable!()
            };
            let images: Vec<(String, Option<PathBuf>)> = match item {
                ItemContent::ImageRead { path, .. } => {
                    let path = cwd.join(path);
                    let title = path.file_name().map_or_else(
                        || path.display().to_string(),
                        |name| name.to_string_lossy().into_owned(),
                    );
                    vec![(title, Some(path))]
                }
                ItemContent::ToolCall {
                    image_reads, name, ..
                } => (0..image_reads.len())
                    .map(|index| (format!("{name} · {}", index + 1), None))
                    .collect(),
                _ => unreachable!(),
            };
            let copy = crate::chat::tools::copy_items(entry);
            images
                .into_iter()
                .enumerate()
                .map(move |(index, (title, path))| {
                    let tile = Tile {
                        entry_id: entry.id.clone(),
                        copy: copy.clone(),
                        index,
                        title,
                        path,
                    };
                    (tile.key(), tile)
                })
        })
        .collect();
    tile_row(
        host,
        ss!(
            "image-tiles-{}",
            entries.first().map_or("", |entry| entry.id.as_str())
        ),
        tiles,
        session_id,
        motion,
        window,
        cx,
    )
}

#[derive(Clone)]
pub(crate) struct Tile {
    entry_id: String,
    copy: Vec<(String, String)>,
    index: usize,
    title: String,
    path: Option<PathBuf>,
}

impl Tile {
    pub(crate) fn of(entry: &TimelineEntry, index: usize, title: String) -> Self {
        Self {
            entry_id: entry.id.clone(),
            copy: crate::chat::tools::copy_items(entry),
            index,
            title,
            path: None,
        }
    }

    pub(crate) fn key(&self) -> SmolStr {
        ss!("image-read-{}-{}", self.entry_id, self.index)
    }
}

pub(crate) fn tile_row(
    host: ImageHost,
    id: SmolStr,
    tiles: Vec<(SmolStr, Tile)>,
    session_id: &str,
    motion: &crate::motion::owned::Owned,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let count = tiles.len() as u64;
    let session_id = session_id.to_owned();
    let glide = motion.glide_state(format!("{id}-glide"));
    let row = crate::motion::keyed::keyed_owned(
        motion,
        id,
        crate::motion::keyed::Fold::Across(0.),
        tiles,
        window,
        cx,
        |_, tile, _, cx| item_tile(host, tile.clone(), &session_id, motion, cx),
    )
    .render(hstack().fill_width().gap(8.0).flex_wrap());
    crate::motion::SizeGlide::new(&glide, row)
        .on_change(count)
        .widget()
}

pub(crate) fn sampled_tile_row(
    host: ImageHost,
    id: SmolStr,
    tiles: Vec<(SmolStr, Tile)>,
    session_id: String,
    motion: &crate::motion::owned::Owned,
) -> Widget {
    let motion = motion.clone();
    crate::motion::Sampled::new(move |window, cx| {
        tile_row(host, id, tiles, &session_id, &motion, window, cx)
    })
    .widget()
}

pub(crate) fn item_tile(
    host: ImageHost,
    tile: Tile,
    session_id: &str,
    motion: &crate::motion::owned::Owned,
    cx: &ClientUi,
) -> Widget {
    let Tile {
        entry_id,
        copy: copy_items,
        index,
        title,
        path,
    } = tile;
    let preview = || {
        crate::store::item_image_preview(
            host,
            session_id.into(),
            entry_id.clone(),
            index,
            120.,
            80.,
        )
    };
    let original = item_original(host, session_id, &entry_id, index, preview());
    crate::material::accessible_clickable(
        crate::scene::block()
            .width(120.)
            .height(80.)
            .flex_shrink(0.)
            .pointer()
            .round(crate::material::radius_card(cx))
            .clip()
            .background(cx.theme().muted)
            .child(crate::motion::Sampled::new({
                let source = preview();
                let id = ss!("image-read-{entry_id}-{index}");
                let motion = motion.clone();
                move |window, cx| {
                    let arrived = crate::motion::image_arrival(
                        crate::motion::Clock::from(&motion),
                        id,
                        &source,
                        STEP,
                        window,
                        cx,
                    );
                    crate::scene::picture(source)
                        .id("tool-image")
                        .fill_width()
                        .fill_height()
                        .object_fit(ImageFit::Cover)
                        .opacity(arrived)
                        .with_fallback(crate::image_viewer::unpreviewed(true, false, cx))
                        .widget()
                }
            })),
        ss!("image-read-{entry_id}-{index}"),
        Role::Button,
        title.clone(),
        cx,
    )
    .dbg(format!("image-read-{entry_id}-{index}"))
    .on_activate({
        let (original, title) = (original.clone(), title.clone());
        move |_, window, cx| {
            crate::image_viewer::open(original.clone(), title.clone(), window, cx);
        }
    })
    .context_menu(move |mut menu, _, cx| {
        if let Some(image) = original.savable() {
            menu = menu.image_items(image, title.to_string(), cx).separator();
        }
        if let Some(path) = &path {
            menu = menu.path_items(&path.to_string_lossy(), None);
        }
        copy_items
            .iter()
            .cloned()
            .fold(menu, |menu, (label, text)| menu.menu(label, CopyText(text)))
    })
    .touch(crate::window_seam::is_mobile(cx))
    .widget()
}

pub(crate) fn item_original(
    host: ImageHost,
    session_id: &str,
    entry_id: &str,
    index: usize,
    preview: crate::scene::PictureSource,
) -> crate::image_viewer::ViewerSource {
    crate::image_viewer::ViewerSource::original(
        host,
        tcode_protocol::OriginalTarget::Item {
            session_id: session_id.into(),
            item_id: entry_id.into(),
            image_index: index,
        },
        preview,
    )
}
