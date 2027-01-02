mod acp_panel;
mod add_project_dialog;
mod address;
mod agents_panel;
pub mod assets;
pub mod attachment;
mod attachments;
mod attention;
mod change_project_root_dialog;
pub mod chat;
mod collaboration_settings;
mod commit_dialog;
mod composer;
mod composer_trigger;
mod context_meter;
mod control;
mod conversation_ui;
mod cut_off;
mod device;
pub(crate) mod diff;
mod dsl;
pub mod scene;
pub mod session;
pub(crate) use dsl::*;
pub(crate) use i18n::{counted, tr_scope};
mod edge_back;
mod env_editor;
pub(crate) mod git;
mod harness_dialog;
mod highlight;
mod host_file;
mod host_permissions;
pub mod html;
pub mod i18n;
pub mod icon;
mod image_save;
mod image_viewer;
#[cfg(all(feature = "local-permissions", target_os = "macos"))]
mod local_permissions;
mod machines;
#[cfg(target_os = "macos")]
mod macos_backdrop;
#[cfg(target_os = "macos")]
pub use macos_backdrop::install as install_backdrop;
pub mod markdown;
pub mod material;
mod mention_chip;
mod motion;
mod move_project_dialog;
mod move_thread_dialog;
pub mod overlay;
pub mod pairing;
pub mod palette;
mod panes;
mod pasteboard;
#[cfg(feature = "browser")]
pub use pasteboard::browser_files;
#[cfg(all(preview_backend, target_os = "android"))]
pub mod android_preview;
mod plan_panel;
mod plugins_settings;
mod preview_panel;
mod project_icon;
pub(crate) mod provider_card;
mod provider_login_dialog;
mod provider_model_picker;
pub(crate) mod provider_models;
pub(crate) mod provider_status;
mod quote_chip;
mod recent_cache;
pub mod remote;
mod run;
pub(crate) mod runtime_event;
mod save_file;
pub mod scope;
mod scroll;
pub mod scroll_capture;
pub mod settings;
mod settings_page;
pub mod settings_rows;
mod shell;
mod shortcut;
pub mod sidebar;
pub mod sizing;
mod source_control_settings;
pub mod store;
mod terminal_drawer;
mod terminal_key_bar;
#[cfg(test)]
mod test_client;
#[cfg(test)]
mod test_frames;
pub mod theme;
mod thread_export;
pub mod time;
pub(crate) mod toast;
mod touch_selection;
pub mod typography;
pub(crate) mod usage;
mod usage_page;
pub mod widgets;
mod width_frame;
mod window_caption;
pub(crate) mod window_seam;
mod window_state;
mod workflow_run;
mod workspace;
mod workspace_walk;

pub use i18n::{
    LANGUAGE_ENGLISH, LANGUAGE_JAPANESE, LANGUAGE_SIMPLIFIED_CHINESE, apply_locale, resolve_locale,
    set_locale, translate, translate_with_args,
};
pub use run::{
    ClientWindow, ShellOptions, THEME_JSON, flattened_theme_json, init_client, run_shell,
};
pub(crate) use shell::window_drag_area;
pub use shell::{
    AppShell, DEFAULT_WINDOW_WIDTH, NavigationStore, Quit, ShellPlace, ShellSetup, TogglePalette,
    can_swipe_back, handle_back, update_edge_back,
};
pub use thread_export::format_size;
pub use window_seam::force_mobile_layout;
pub use window_state::WindowState;

pub fn remember_window(
    size: Option<fuju::Size>,
    maximized: bool,
    cx: &mut crate::session::ClientUi,
) {
    let points = |length: f32| length.round() as u32;
    let size = size.map(|size| (points(size.width), points(size.height)));
    device::DevicePreferences::set_window(size, maximized, cx);
}

pub fn tray_enabled(cx: &crate::session::ClientUi) -> bool {
    device::DevicePreferences::tray(cx)
}

pub fn starts_in_tray(
    client: std::rc::Rc<dyn tcode_client::host::ClientHost>,
    cx: &mut crate::session::ClientUi,
) -> bool {
    device::DevicePreferences::install(client, cx);
    device::DevicePreferences::tray(cx) && device::DevicePreferences::start_in_tray(cx)
}

pub fn observe_device_preferences(
    cx: &mut crate::session::ClientUi,
    mut changed: impl FnMut(&mut crate::session::ClientUi) + 'static,
) -> crate::session::Subscription {
    let preferences = device::DevicePreferences::entity(cx);
    cx.observe(&preferences, move |_, cx| changed(cx))
}

static CLIENT_DATA_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn set_client_data_dir(dir: std::path::PathBuf) {
    let _ = CLIENT_DATA_DIR.set(dir);
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn client_data_dir() -> Option<&'static std::path::Path> {
    CLIENT_DATA_DIR.get().map(std::path::PathBuf::as_path)
}

pub(crate) fn preview_backend() -> bool {
    cfg!(preview_backend)
}

macro_rules! builders {
    (flag => $( $vis:vis $name:ident ),* $(,)?) => {
        $( $vis fn $name(mut self) -> Self { self.$name = true; self } )*
    };
    (val => $( $vis:vis $name:ident ($ty:ty) ),* $(,)?) => {
        $( $vis fn $name(mut self, value: $ty) -> Self { self.$name = value; self } )*
    };
    (some => $( $vis:vis $name:ident ($ty:ty) ),* $(,)?) => {
        $( $vis fn $name(mut self, value: $ty) -> Self { self.$name = Some(value); self } )*
    };
    (into => $( $vis:vis $name:ident ($ty:ty) ),* $(,)?) => {
        $( $vis fn $name(mut self, value: $ty) -> Self { self.$name = value.into(); self } )*
    };
    (into $target:ident => $( $vis:vis $name:ident ($ty:ty) ),* $(,)?) => {
        $( $vis fn $name(mut self, value: $ty) -> Self { self.$name = Some(value.$target()); self } )*
    };
    (opt_str => $( $vis:vis $name:ident ),* $(,)?) => {
        $( $vis fn $name(mut self, value: impl Into<smol_str::SmolStr>) -> Self { self.$name = Some(value.into()); self } )*
    };
    (clone => $( $vis:vis $name:ident (&$ty:ty) ),* $(,)?) => {
        $( $vis fn $name(mut self, value: &$ty) -> Self { self.$name = value.clone(); self } )*
    };
    (clone_some => $( $vis:vis $name:ident (&$ty:ty) ),* $(,)?) => {
        $( $vis fn $name(mut self, value: &$ty) -> Self { self.$name = Some(value.clone()); self } )*
    };
    (box_fn => $( $vis:vis $name:ident ($ty:ty) ),* $(,)?) => {
        $( $vis fn $name(mut self, value: $ty) -> Self { self.$name = Some(Box::new(value)); self } )*
    };
    (set => $( $vis:vis $name:ident : $field:ident = $val:expr ),* $(,)?) => {
        $( $vis fn $name(mut self) -> Self { self.$field = $val; self } )*
    };
    (rc => $( $vis:vis $name:ident ($ty:ty) ),* $(,)?) => {
        $( $vis fn $name(mut self, handler: $ty) -> Self { self.$name = Some(std::rc::Rc::new(handler)); self } )*
    };
    (delegate $field:ident => $( $vis:vis $name:ident ($($arg:ident: $ty:ty),*) ),* $(,)?) => {
        $( $vis fn $name(mut self $(, $arg: $ty)*) -> Self { self.$field = self.$field.$name($($arg),*); self } )*
    };
}
pub(crate) use builders;

macro_rules! ss {
    ($($tt:tt)*) => {
        smol_str::SmolStr::from(format!($($tt)*))
    };
}
pub(crate) use ss;

macro_rules! actions {
    ($ns:ident => $($body:tt)*) => {
        $crate::actions!(@items ($ns, (Clone, PartialEq, Eq, serde::Deserialize)) $($body)*);
    };
    ($ns:ident @copy => $($body:tt)*) => {
        $crate::actions!(@items ($ns, (Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)) $($body)*);
    };
    ($ns:ident @partial => $($body:tt)*) => {
        $crate::actions!(@items ($ns, (Clone, PartialEq, serde::Deserialize)) $($body)*);
    };
    ($ns:ident @debug => $($body:tt)*) => {
        $crate::actions!(@items ($ns, (Clone, Debug, PartialEq, Eq, serde::Deserialize)) $($body)*);
    };
    (@items $meta:tt) => {};
    (@items ($ns:ident, ($($derive:path),+)) $vis:vis enum $name:ident { $($body:tt)* } $($rest:tt)*) => {
        #[derive($($derive),+)]

        $vis enum $name { $($body)* }
        $crate::actions!(@items ($ns, ($($derive),+)) $($rest)*);
    };
    (@items ($ns:ident, ($($derive:path),+)) $vis:vis struct $name:ident { $($body:tt)* } $($rest:tt)*) => {
        #[derive($($derive),+)]

        $vis struct $name { $($body)* }
        $crate::actions!(@items ($ns, ($($derive),+)) $($rest)*);
    };
    (@items ($ns:ident, ($($derive:path),+)) $vis:vis struct $name:ident ( $($body:tt)* ); $($rest:tt)*) => {
        #[derive($($derive),+)]

        $vis struct $name ( $($body)* );
        $crate::actions!(@items ($ns, ($($derive),+)) $($rest)*);
    };
    (@items ($ns:ident, ($($derive:path),+)) $vis:vis struct $name:ident; $($rest:tt)*) => {
        #[derive($($derive),+)]

        $vis struct $name;
        $crate::actions!(@items ($ns, ($($derive),+)) $($rest)*);
    };
}
pub(crate) use actions;

macro_rules! impl_styled {
    ($($ty:ty => $field:ident),+ $(,)?) => {
        $(
            impl crate::scene::Decorate for $ty {
                fn style(&mut self) -> &mut crate::scene::Skin {
                    &mut self.$field
                }
            }
        )+
    };
}
pub(crate) use impl_styled;

pub(crate) trait ContextSpawnExt<V: 'static> {
    fn spawn_then<T: 'static>(
        &mut self,
        task: crate::session::Task<T>,
        on_done: impl FnOnce(&mut V, T, &mut crate::session::ModelCx<V>) + 'static,
    );

    fn spawn_in_then<T: 'static>(
        &mut self,
        window: &mut crate::session::Surface,
        task: crate::session::Task<T>,
        on_done: impl FnOnce(&mut V, T, &mut crate::session::Surface, &mut crate::session::ModelCx<V>)
        + 'static,
    );

    fn spawn_recv<T: 'static>(
        &mut self,
        rx: async_channel::Receiver<T>,
        on_item: impl FnMut(&mut V, T, &mut crate::session::ModelCx<V>) + 'static,
    ) -> crate::session::Task<()>;

    fn spawn_in_recv<T: 'static>(
        &mut self,
        window: &mut crate::session::Surface,
        rx: async_channel::Receiver<T>,
        on_item: impl FnMut(&mut V, T, &mut crate::session::Surface, &mut crate::session::ModelCx<V>)
        + 'static,
    ) -> crate::session::Task<()>;

    fn spawn_after(
        &mut self,
        delay: std::time::Duration,
        on_done: impl FnOnce(&mut V, &mut crate::session::ModelCx<V>) + 'static,
    ) -> crate::session::Task<()>;

    fn spawn_in_after(
        &mut self,
        window: &mut crate::session::Surface,
        delay: std::time::Duration,
        on_done: impl FnOnce(&mut V, &mut crate::session::Surface, &mut crate::session::ModelCx<V>)
        + 'static,
    ) -> crate::session::Task<()>;
}

impl<V: 'static> ContextSpawnExt<V> for crate::session::ModelCx<'_, V> {
    fn spawn_then<T: 'static>(
        &mut self,
        task: crate::session::Task<T>,
        on_done: impl FnOnce(&mut V, T, &mut crate::session::ModelCx<V>) + 'static,
    ) {
        self.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| on_done(this, result, cx));
        })
        .detach();
    }

    fn spawn_in_then<T: 'static>(
        &mut self,
        window: &mut crate::session::Surface,
        task: crate::session::Task<T>,
        on_done: impl FnOnce(&mut V, T, &mut crate::session::Surface, &mut crate::session::ModelCx<V>)
        + 'static,
    ) {
        self.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| on_done(this, result, window, cx));
        })
        .detach();
    }

    fn spawn_recv<T: 'static>(
        &mut self,
        rx: async_channel::Receiver<T>,
        mut on_item: impl FnMut(&mut V, T, &mut crate::session::ModelCx<V>) + 'static,
    ) -> crate::session::Task<()> {
        self.spawn(async move |this, cx| {
            while let Ok(item) = rx.recv().await {
                if this.update(cx, |this, cx| on_item(this, item, cx)).is_err() {
                    break;
                }
            }
        })
    }

    fn spawn_in_recv<T: 'static>(
        &mut self,
        window: &mut crate::session::Surface,
        rx: async_channel::Receiver<T>,
        mut on_item: impl FnMut(
            &mut V,
            T,
            &mut crate::session::Surface,
            &mut crate::session::ModelCx<V>,
        ) + 'static,
    ) -> crate::session::Task<()> {
        self.spawn_in(window, async move |this, cx| {
            while let Ok(item) = rx.recv().await {
                if this
                    .update_in(cx, |this, window, cx| on_item(this, item, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
    }

    fn spawn_after(
        &mut self,
        delay: std::time::Duration,
        on_done: impl FnOnce(&mut V, &mut crate::session::ModelCx<V>) + 'static,
    ) -> crate::session::Task<()> {
        self.spawn(async move |this, cx| {
            cx.clock().sleep(delay).await;
            let _ = this.update(cx, on_done);
        })
    }

    fn spawn_in_after(
        &mut self,
        window: &mut crate::session::Surface,
        delay: std::time::Duration,
        on_done: impl FnOnce(&mut V, &mut crate::session::Surface, &mut crate::session::ModelCx<V>)
        + 'static,
    ) -> crate::session::Task<()> {
        self.spawn_in(window, async move |this, cx| {
            cx.clock().sleep(delay).await;
            let _ = this.update_in(cx, on_done);
        })
    }
}

pub(crate) trait WindowSpawnExt {
    fn spawn_then<T: 'static>(
        &mut self,
        cx: &mut crate::session::ClientUi,
        task: crate::session::Task<T>,
        on_done: impl FnOnce(T, &mut crate::session::Surface, &mut crate::session::ClientUi) + 'static,
    );
}

impl WindowSpawnExt for crate::session::Surface {
    fn spawn_then<T: 'static>(
        &mut self,
        cx: &mut crate::session::ClientUi,
        task: crate::session::Task<T>,
        on_done: impl FnOnce(T, &mut crate::session::Surface, &mut crate::session::ClientUi) + 'static,
    ) {
        self.spawn(cx, async move |cx| {
            let result = task.await;
            let _ = cx.with_surface(|window, cx| on_done(result, window, cx));
        })
        .detach();
    }
}

mod pull_requests;
