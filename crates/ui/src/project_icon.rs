use crate::motion::STEP;
use crate::scene::RowList;
use crate::ui_prelude::*;
use crate::widgets::scrollbar::Scrollbar;
use crate::{
    store::WorkspaceStore, store::images, widgets::input::Input, widgets::input::InputEvent,
    widgets::input::InputState,
};

use crate::scene::Build as _;
use crate::scene::Control;
use crate::session::Subscription;
use fuju::Role;
use std::{path::PathBuf, rc::Rc};
use tcode_core::project::Project;
use tcode_protocol::{IconImageEntry, QueryResponse};

const TILE_WIDTH: f32 = 96.;
const TILE_GAP: f32 = 8.;

pub(crate) fn label(project: &Project) -> String {
    if project.quick_chat {
        tr_s!("sidebar.quick_chat")
    } else {
        project.name.clone()
    }
}

pub(crate) fn group_label(project: &Project) -> String {
    if project.quick_chat {
        tr_s!("sidebar.quick_chats")
    } else {
        project.name.clone()
    }
}

pub(crate) fn artwork(host: images::ImageHost, project: &Project, size: f32) -> Widget {
    if project.quick_chat {
        return Icon::empty()
            .path("icons/message-square.svg")
            .size(size)
            .fixed()
            .widget();
    }
    Artwork {
        id: format!("project-artwork-{}-{size}", project.id).into(),
        source: images::project_icon(host, project, size),
        size,
    }
    .widget()
}

struct Artwork {
    id: SmolStr,
    source: crate::scene::PictureSource,
    size: f32,
}

impl Control for Artwork {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let size = self.size;
        let arrived = crate::motion::image_arrival(
            crate::motion::Clock::Element,
            self.id,
            &self.source,
            STEP,
            window,
            cx,
        );
        crate::scene::picture(self.source)
            .size(size)
            .fixed()
            .opacity(arrived)
            .with_fallback(move || Icon::new(IconName::Folder).size(size).widget())
    }
}

pub(crate) fn open(
    store: Model<WorkspaceStore>,
    project: Project,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let picker = cx.model(|cx| Picker::new(store, project, window, cx));
    picker.update(cx, |picker, cx| {
        picker.browse(picker.project.root.clone(), window, cx)
    });
    window.open_entity_dialog(cx, picker, |dialog, _, _, _| {
        dialog.title(tr!("project_icon.title")).wide()
    });
}

struct Picker {
    store: Model<WorkspaceStore>,
    project: Project,
    path: Model<InputState>,
    search: Model<InputState>,
    parent: Option<PathBuf>,
    entries: Vec<IconImageEntry>,
    selected: Option<PathBuf>,
    loading: bool,
    saving: bool,
    error: Option<String>,
    generation: u64,
    grid_width: f32,
    grid_scroll: RowList,
    _subscriptions: Vec<Subscription>,
}

impl Picker {
    fn new(
        store: Model<WorkspaceStore>,
        project: Project,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Self {
        let path = cx.model(|cx| InputState::new(window, cx));
        let search =
            cx.model(|cx| InputState::new(window, cx).placeholder(tr!("project_icon.search")));
        let subscriptions = vec![
            cx.subscribe_in(&path, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) && !this.saving {
                    this.browse(
                        PathBuf::from(this.path.read(cx).value().as_str()),
                        window,
                        cx,
                    );
                }
            }),
            cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.changed()),
        ];
        Self {
            store,
            project,
            path,
            search,
            parent: None,
            entries: Vec::new(),
            selected: None,
            loading: false,
            saving: false,
            error: None,
            generation: 0,
            grid_width: 0.,
            grid_scroll: RowList::new(0, 180.),
            _subscriptions: subscriptions,
        }
    }

    fn browse(&mut self, directory: PathBuf, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        self.error = None;
        self.selected = None;
        self.entries.clear();
        self.grid_scroll.restore(Default::default());
        self.path.update(cx, |input, cx| {
            input.set_value(directory.to_string_lossy().to_string(), window, cx)
        });
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        let task = self
            .store
            .update(cx, |store, cx| store.browse_icon_images(directory, cx));
        cx.spawn_in_then(window, task, move |this, result, window, cx| {
            if this.generation != generation {
                return;
            }
            this.loading = false;
            match result {
                Ok(QueryResponse::IconImages {
                    directory,
                    parent,
                    entries,
                }) => {
                    this.path.update(cx, |input, cx| {
                        input.set_value(directory.to_string_lossy().to_string(), window, cx)
                    });
                    this.parent = parent;
                    this.entries = entries;
                }
                Err(error) => this.error = Some(error.message),
                _ => this.error = Some(tr_s!("project_icon.load_failed")),
            }
            cx.changed();
        });
        cx.changed();
    }

    fn save(&mut self, path: Option<PathBuf>, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        self.error = None;
        let task = self.store.update(cx, |store, cx| {
            store.set_project_icon(self.project.id.clone(), path, cx)
        });
        cx.spawn_in_then(window, task, move |this, result, window, cx| {
            this.saving = false;
            match result {
                Ok(_) => {
                    window.close_dialog(cx);
                }
                Err(error) => this.error = Some(error.message),
            }
            cx.changed();
        });
        cx.changed();
    }

    fn render_tile(
        &self,
        entry: &IconImageEntry,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        let path = entry.path.clone();
        let is_dir = entry.is_dir;
        let is_selected = self.selected.as_ref() == Some(&path);
        let content = if is_dir {
            Icon::new(IconName::Folder).size(32.).muted_fg(cx).widget()
        } else {
            let source = images::icon_thumbnail(self.store.read(cx).image_host(), path.clone());
            let arrived = crate::motion::image_arrival(
                crate::motion::Clock::Element,
                ss!("icon-thumbnail-{}", entry.name),
                &source,
                STEP,
                window,
                cx,
            );
            crate::scene::picture(source)
                .size(64.)
                .opacity(arrived)
                .with_fallback(|| Icon::empty().path("icons/image.svg").size(28.).widget())
                .widget()
        };
        let id = ss!("icon-file-{}", entry.name);
        let (border, bg) = if is_selected {
            (cx.theme().primary, cx.theme().accent)
        } else {
            (cx.theme().border, cx.theme().background)
        };
        let border = crate::motion::step((id.clone(), "border"), border, window, cx);
        let bg = crate::motion::step((id.clone(), "bg"), bg, window, cx);
        let (hover, on_hover) = crate::motion::hover_fill(
            crate::motion::Clock::Element,
            id.clone(),
            cx.theme().accent.opacity(0.),
            cx.theme().accent,
            &crate::material::HOVER.into(),
            window,
            cx,
        );
        kids!(
            crate::material::accessible_clickable(
                vstack(),
                id,
                Role::Button,
                entry.name.clone(),
                cx
            )
            .aria_selected(is_selected)
            .test_id(clone_move!(name = entry.name => move || format!("icon-file-{name}")))
            .width(TILE_WIDTH)
            .height(108.)
            .pad(8.0)
            .gap(4.0)
            .items_center()
            .justify_center()
            .round(crate::material::radius_card(cx))
            .border(1.)
            .border_color(border)
            .background(bg)
            .on_hover(on_hover)
            .pointer(),
            block()
                .fill_abs()
                .round(crate::material::radius_card(cx))
                .background(hover),
            block().height(68.).center().child(content),
            block()
                .fill_width()
                .clip()
                .text_secondary(false, cx)
                .child(fade_text(entry.name.clone()))
        )
        .on_activate(cx.handler(move |this, _, window, cx| {
            if this.saving {
                return;
            }
            if is_dir {
                this.browse(path.clone(), window, cx);
            } else {
                this.selected = Some(path.clone());
                this.error = None;
                cx.changed();
            }
        }))
        .widget()
    }
}

impl Component for Picker {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let search = self.search.read(cx).value().to_lowercase();
        let selected = self.selected.clone();
        let busy = self.saving;
        let parent = self.parent.clone();
        let root = self.project.root.clone();
        let host = self
            .store
            .read(cx)
            .remote_host_name()
            .map(str::to_owned)
            .unwrap_or_else(|| tr_s!("project_icon.this_machine"));
        let matches: Rc<Vec<usize>> = Rc::new(
            (0..self.entries.len())
                .filter(|&index| self.entries[index].name.to_lowercase().contains(&search))
                .collect(),
        );
        let columns = ((f32::from(self.grid_width) + TILE_GAP) / (TILE_WIDTH + TILE_GAP))
            .floor()
            .max(1.) as usize;
        let viewport_height =
            (f32::from(window.viewport_size().height) * 0.9 - 360.).clamp(48., 320.);
        let leaving = crate::motion::shown_if("icon-file-loading", self.loading, window, cx);
        let arriving = crate::motion::step(
            ("icon-file-grid", "opacity"),
            if self.loading { 0. } else { 1. },
            window,
            cx,
        );
        let content = if self.loading {
            crate::material::empty_row(tr!("project_icon.loading"), cx).widget()
        } else if matches.is_empty() {
            crate::material::empty_row(tr!("project_icon.empty"), cx).widget()
        } else {
            let rows = matches.len().div_ceil(columns);
            if rows != self.grid_scroll.len() {
                self.grid_scroll.reset(rows);
            }
            let scroll = self.grid_scroll.clone();
            let list = crate::scene::list(
                scroll.clone(),
                cx.processor(move |this, ix: usize, window, cx| {
                    let tiles = &matches[ix * columns..matches.len().min((ix + 1) * columns)];
                    hstack()
                        .gap(TILE_GAP)
                        .pad_bottom(TILE_GAP)
                        .children(
                            tiles
                                .iter()
                                .map(|&index| this.render_tile(&this.entries[index], window, cx)),
                        )
                        .widget()
                }),
            )
            .id("icon-file-rows");
            kids!(
                block().fill(),
                crate::scroll::page_viewport("icon-file-grid-bounce", &scroll, list,),
                Scrollbar::vertical(&self.grid_scroll).id("icon-file-scrollbar")
            )
            .widget()
        };
        let picker = cx.owner().downgrade();
        kids!(
            kids!(
                vstack().id_dbg("project-icon-picker").gap(12.0),
                kids!(
                    hstack().gap(8.0).items_center(),
                    artwork(self.store.read(cx).image_host(), &self.project, 32.,),
                    kids!(
                        vstack(),
                        crate::typography::body(fade_text(self.project.name.clone()), false, cx,),
                        crate::typography::secondary(host, false, cx)
                    )
                ),
                kids!(
                    hstack().gap(8.0),
                    Button::new("icon-project-root")
                        .ghost()
                        .icon(IconName::Folder)
                        .tooltip(tr!("project_icon.project_folder"))
                        .disabled(busy)
                        .on_activate(cx.handler(move |this, _, window, cx| {
                            this.browse(root.clone(), window, cx)
                        })),
                    Button::new("icon-parent")
                        .ghost()
                        .icon(IconName::ArrowUp)
                        .tooltip(tr!("project_icon.parent"))
                        .disabled(parent.is_none() || busy)
                        .on_activate(cx.handler(move |this, _, window, cx| {
                            if let Some(parent) = &parent {
                                this.browse(parent.clone(), window, cx);
                            }
                        })),
                    block().id_dbg("icon-path").grow_min().child(
                        Input::new(&self.path)
                            .aria_label(tr!("project_icon.folder"))
                            .disabled(busy),
                    ),
                    Button::new("icon-go")
                        .label(tr!("project_icon.go"))
                        .disabled(busy)
                        .on_activate(cx.handler(|this, _, window, cx| {
                            this.browse(
                                PathBuf::from(this.path.read(cx).value().as_str()),
                                window,
                                cx,
                            )
                        }))
                ),
                Input::new(&self.search).aria_label(tr!("project_icon.search")),
                block()
                    .id("icon-file-grid")
                    .height(viewport_height)
                    .child(
                        block()
                            .fill()
                            .when(!self.loading, |grid| grid.opacity(arriving))
                            .child(content),
                    )
                    .when_some(leaving.filter(|_| !self.loading), |grid, leaving| {
                        grid.child(
                            block().absolute().top(0.0).left(0.0).right(0.0).child(
                                leaving.fade(crate::material::empty_row(
                                    tr!("project_icon.loading"),
                                    cx,
                                )),
                            ),
                        )
                    })
                    .on_layout(move |bounds, _, cx| {
                        _ = picker.update(cx, |picker, cx| {
                            if picker.grid_width != bounds.width {
                                picker.grid_width = bounds.width;
                                cx.changed();
                            }
                        });
                    })
            )
            .when_some(
                crate::motion::shown("icon-error", self.error.clone(), window, cx),
                |el, error| {
                    el.child(
                        error.fold(
                            block()
                                .text_secondary(false, cx)
                                .ink(cx.theme().danger_foreground)
                                .child(error.value.clone()),
                        ),
                    )
                },
            ),
            crate::typography::secondary(
                self.entries
                    .iter()
                    .find(|entry| Some(&entry.path) == selected.as_ref())
                    .map(|entry| entry.name.clone())
                    .unwrap_or_else(|| tr_s!("project_icon.hint")),
                false,
                cx,
            ),
            kids!(
                hstack().gap(8.0).flex_wrap().justify_between(),
                Button::new("icon-reset")
                    .ghost()
                    .label(tr!("project_icon.default"))
                    .disabled(busy)
                    .on_activate(cx.handler(|this, _, window, cx| this.save(None, window, cx)),),
                kids!(
                    hstack().gap(8.0),
                    Button::new("icon-cancel")
                        .label(tr!("sidebar.cancel"))
                        .disabled(busy)
                        .on_activate(|_, window, cx| window.close_dialog(cx)),
                    Button::new("icon-save")
                        .primary()
                        .label(if busy {
                            tr!("project_icon.saving")
                        } else {
                            tr!("project_icon.choose")
                        })
                        .disabled(selected.is_none() || busy)
                        .on_activate(cx.handler(move |this, _, window, cx| {
                            if let Some(path) = &selected {
                                this.save(Some(path.clone()), window, cx);
                            }
                        }))
                )
            )
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_frames::Driver;

    fn draw(cx: &mut Driver) {
        crate::test_frames::draw(cx);
        cx.flush();
    }

    #[test]
    fn picker_returns_foreign_host_paths_unchanged() {
        let cx = &mut crate::test_frames::Driver::new();
        let host = crate::test_client::ScriptedHost::manual_unseeded(
            crate::store::WorkspaceAttachment::Local,
            cx,
        );
        let (picker, cx) = cx.mount(|window, cx| {
            Picker::new(
                host.store.clone(),
                Project::from_root(PathBuf::from("/project")),
                window,
                cx,
            )
        });
        for path in [r"Q:\host\images\logo.png", "/host/images/logo.png"] {
            picker.update(cx, |picker, cx| {
                picker.entries = vec![IconImageEntry {
                    path: PathBuf::from(path),
                    name: "logo.png".into(),
                    is_dir: false,
                }];
                cx.changed();
            });
            draw(cx);
            let tile = cx.bounds("icon-file-logo.png").unwrap();
            cx.click_at(tile.center(), fuju::Modifiers::default());
            assert_eq!(
                picker.read_with(cx, |picker, _| picker.selected.clone()),
                Some(PathBuf::from(path))
            );
            draw(cx);
            let read: Vec<_> = host
                .queries()
                .into_iter()
                .filter_map(|(_, q)| match q {
                    tcode_protocol::Query::ReadIconImage { path } => Some(path),
                    _ => None,
                })
                .collect();
            assert!(
                read.contains(&PathBuf::from(path)),
                "thumbnail must use the host path: {read:?}"
            );
        }
    }

    #[test]
    fn entering_a_folder_keeps_the_picker_open_and_displays_the_host_listing() {
        let cx = &mut crate::test_frames::Driver::new();
        use tcode_client::HostLink;
        use tcode_protocol::{ClientPayload, HostMessage, Query, decode_client_line, encode_line};
        cx.with_client(crate::test_client::init);
        let root = PathBuf::from("/host/project");
        let folder = root.join("pictures");
        let project = Project::from_root(root.clone());
        let (to_host, requests) = async_channel::unbounded();
        let (replies, from_host) = async_channel::unbounded();
        let link = HostLink::new(to_host, from_host);
        let store = cx.model(|cx| {
            WorkspaceStore::new_attached(
                link.clone(),
                crate::store::WorkspaceAttachment::Local,
                None,
                None,
                cx,
            )
        });
        let _pump = cx.with_client(|cx| cx.local.clone()).spawn(async move {
            link.pump().await;
        });
        let requested_folder = folder.clone();
        let _host = cx.with_client(|cx| cx.local.clone()).spawn(async move {
            while let Ok(line) = requests.recv().await {
                let request = decode_client_line(&line).unwrap();
                let response = match request.payload {
                    ClientPayload::Query(Query::BrowseIconImages { directory }) => {
                        let entries = if directory == root {
                            vec![IconImageEntry {
                                path: requested_folder.clone(),
                                name: "pictures".into(),
                                is_dir: true,
                            }]
                        } else {
                            assert_eq!(directory, requested_folder);
                            vec![IconImageEntry {
                                path: directory.join("logo.png"),
                                name: "logo.png".into(),
                                is_dir: false,
                            }]
                        };
                        QueryResponse::IconImages {
                            parent: directory.parent().map(PathBuf::from),
                            directory,
                            entries,
                        }
                    }
                    ClientPayload::Query(Query::ReadIconImage { .. }) => QueryResponse::FileBytes(
                        include_bytes!("../../../assets/icons/app/tcode.png").to_vec(),
                    ),
                    _ => continue,
                };
                replies
                    .send(
                        encode_line(&HostMessage::QueryResult {
                            id: request.id,
                            result: Ok(response),
                        })
                        .unwrap(),
                    )
                    .await
                    .unwrap();
            }
        });
        let (_, cx) = crate::test_client::open_empty_root(cx);
        cx.resize(fuju::Size::new(390., 700.));
        cx.update(|window, cx| open(store.clone(), project, window, cx));
        draw(cx);
        let path = cx.bounds("icon-path").unwrap();
        cx.click_at(path.center(), fuju::Modifiers::default());
        cx.dispatch_action(crate::widgets::input::SelectAll);
        cx.type_text(folder.to_str().unwrap());
        cx.keys("enter");
        draw(cx);
        assert!(
            cx.bounds("project-icon-picker").is_some(),
            "Enter dismissed the picker"
        );
        assert!(cx.bounds("icon-file-logo.png").is_some());
        cx.update(|window, cx| window.close_dialog(cx));
    }
}
